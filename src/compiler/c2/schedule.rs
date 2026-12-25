//! Which block each machine node goes to, and in what order (share/opto/gcm.cpp, domgraph.cpp
//! and lcm.cpp).

use super::graph::Test;
use super::machine::*;
use super::matcher::{Matched, Writer};
use super::types::Kind;
use crate::compiler::code::NULL_PAGE;
use crate::compiler::Bailout;

/// What an iteration is taken for that isn't known to end: BLOCK_FREQUENCY and the
/// bounds of CFGLoop::compute_freq.
const LEAST_EXIT_PROBABILITY: f64 = 1e-6;
/// PROB_LIKELY_MAG(1): a loop goes on, if nothing is known of it.
const STAYS_IN_LOOP: f64 = 0.9;

/// PhaseCFG::do_global_code_motion
pub(super) fn schedule(mut m: Matched) -> Result<MachineCode, Bailout> {
    find_dominators(&mut m.blocks);
    find_loops(&mut m.blocks);
    estimate_frequencies(&mut m.blocks, &m.probabilities);

    let mut placed = { let users = find_users(&m); place(&mut m, &users)? };
    // In WebAssembly nothing faults.
    let null_checks: Vec<_> = (0..m.blocks.len()).map(|b| if cfg!(target_family = "wasm") { None } else { implicit_null_check(&mut m, &mut placed, b) }).collect();
    let users = find_users(&m);
    let mut members = vec![vec![]; m.blocks.len()];
    for (n, &b) in placed.iter().enumerate() { if !m.nodes[n].machine.inst.is_pinned() { members[b].push(n); } }
    let orders: Vec<_> = (0..m.blocks.len()).map(|b| order_block(&m, &users, &placed, b, &members[b], null_checks[b])).collect();

    #[cfg(target_arch = "x86_64")]
    let classes = m.nodes.iter().map(|n| n.kind.map_or(Class::Int, Class::of)).collect();
    #[cfg(target_family = "wasm")]
    let kinds = m.nodes.iter().map(|n| n.kind.unwrap_or(Kind::Int)).collect();
    let mut nodes: Vec<_> = m.nodes.into_iter().map(|n| Some(n.machine)).collect();
    let mut blocks = m.blocks;
    for (block, order) in blocks.iter_mut().zip(orders) {
        block.code = order.into_iter().map(|n| nodes[n].take().expect("a node in one block")).collect();
    }
    Ok(MachineCode {
        blocks,
        #[cfg(target_family = "wasm")]
        kinds,
        #[cfg(target_arch = "x86_64")]
        classes,
        #[cfg(target_arch = "x86_64")]
        slots: vec![],
    })
}

/// Cooper, Harvey and Kennedy's algorithm. HotSpot has Lengauer and Tarjan's.
fn find_dominators(blocks: &mut [Block]) {
    let mut idom = vec![usize::MAX; blocks.len()];
    idom[0] = 0;
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for b in 1..blocks.len() {
            let mut common = usize::MAX;
            for &p in blocks[b].preds.iter().filter(|&&p| idom[p] != usize::MAX) {
                if common == usize::MAX { common = p; continue; }
                let mut other = p;
                while common != other { if common > other { common = idom[common]; } else { other = idom[other]; } }
            }
            changed |= std::mem::replace(&mut idom[b], common) != common;
        }
    }
    for b in 0..blocks.len() {
        blocks[b].idom = idom[b];
        blocks[b].depth = if b == 0 { 0 } else { blocks[idom[b]].depth + 1 };
    }
}

fn common_dominator(blocks: &[Block], mut a: usize, mut b: usize) -> usize {
    while a != b { if blocks[a].depth >= blocks[b].depth { a = blocks[a].idom; } else { b = blocks[b].idom; } }
    a
}
fn dominates(blocks: &[Block], a: usize, mut b: usize) -> bool {
    while blocks[b].depth > blocks[a].depth { b = blocks[b].idom; }
    a == b
}

/// PhaseCFG::create_loop_tree. All loops have one entry: the parser refuses others.
fn find_loops(blocks: &mut [Block]) {
    // Inner headers come later in reverse post-order, so theirs is the last word.
    for header in 0..blocks.len() {
        let mut todo: Vec<_> = blocks[header].preds.iter().copied().filter(|&p| dominates(blocks, header, p)).collect();
        if todo.is_empty() { continue; }
        blocks[header].outer_loop = blocks[header].innermost_loop;
        let mut is_inside = vec![false; blocks.len()];
        is_inside[header] = true;
        while let Some(b) = todo.pop() {
            if !std::mem::replace(&mut is_inside[b], true) { todo.extend(&blocks[b].preds); }
        }
        for (b, _) in is_inside.iter().enumerate().filter(|(_, inside)| **inside) { blocks[b].innermost_loop = Some(header); }
    }
}

fn is_in_loop(blocks: &[Block], block: usize, header: usize) -> bool {
    std::iter::successors(blocks[block].innermost_loop, |&h| blocks[h].outer_loop).any(|h| h == header)
}

/// PhaseCFG::estimate_block_frequency: from the inner loops to the outer ones, how often one
/// run of a loop's header comes back to it; and then how often each block runs.
fn estimate_frequencies(blocks: &mut [Block], probabilities: &[Option<f64>]) {
    let edges: Vec<Vec<f64>> = (0..blocks.len()).map(|b| match blocks[b].succs[..] {
        [yes, no] => {
            let likely = probabilities[b].unwrap_or_else(|| {
                let stays = |to: usize| blocks[b].innermost_loop.is_none_or(|h| is_in_loop(blocks, to, h));
                match (stays(yes), stays(no)) { (true, false) => STAYS_IN_LOOP, (false, true) => 1.0 - STAYS_IN_LOOP, _ => 0.5 }
            });
            vec![likely, 1.0 - likely]
        }
        [_] => vec![1.0],
        // Behind a call that can return: all handlers are unlikely.
        _ => {
            let others = blocks[b].succs.len() as f64 - 1.0;
            let likely = probabilities[b].unwrap_or(1.0 / (others + 1.0));
            std::iter::once(likely).chain(std::iter::repeat((1.0 - likely) / others)).take(blocks[b].succs.len()).collect()
        }
    }).collect();
    // By header: the chance that it is reached again.
    let mut comes_back = vec![0.0f64; blocks.len()];
    let run = |blocks: &[Block], comes_back: &mut [f64], first: usize| {
        let is_member = |b: usize| first == 0 || is_in_loop(blocks, b, first);
        let mut frequency = vec![0.0f64; blocks.len()];
        for b in first..blocks.len() {
            if !is_member(b) { continue; }
            let entries = if b == first { 1.0 } else {
                blocks[b].preds.iter().filter(|&&p| !dominates(blocks, b, p) && is_member(p))
                    .map(|&p| frequency[p] * edges[p][blocks[p].succs.iter().position(|&s| s == b).expect("a successor")]).sum()
            };
            let again = if b == first && first != 0 { 0.0 } else { comes_back[b] };
            frequency[b] = entries / (1.0 - again).max(LEAST_EXIT_PROBABILITY);
        }
        frequency
    };
    for header in (0..blocks.len()).rev() {
        let back: Vec<_> = blocks[header].preds.iter().copied().filter(|&p| dominates(blocks, header, p)).collect();
        if back.is_empty() { continue; }
        let frequency = run(blocks, &mut comes_back, header);
        comes_back[header] = back.iter().map(|&p| frequency[p] * edges[p][blocks[p].succs.iter().position(|&s| s == header).expect("a successor")]).sum::<f64>().min(1.0);
    }
    let frequency = run(blocks, &mut comes_back, 0);
    for (block, f) in blocks.iter_mut().zip(frequency) { block.frequency = f; }
}

fn values(m: &Machine) -> impl Iterator<Item = usize> + '_ { m.uses.iter().filter_map(|u| u.value()).map(|v| v.idx()) }

fn find_users(m: &Matched) -> Vec<Vec<usize>> {
    let mut users = vec![vec![]; m.nodes.len()];
    for (n, node) in m.nodes.iter().enumerate() { for v in values(&node.machine) { users[v].push(n); } }
    users
}

/// PhaseCFG::schedule_early and schedule_late: a block for each node.
fn place(m: &mut Matched, users: &[Vec<usize>]) -> Result<Vec<usize>, Bailout> {
    let blocks = &m.blocks;
    let order = operands_first(m);
    let mut anti_dependences = vec![];
    // The first block where all operands are there, which is the deepest one that has one.
    let mut early = vec![0; m.nodes.len()];
    for &n in &order {
        let node = &m.nodes[n];
        early[n] = node.control;
        if node.machine.inst.is_effect() { continue; }
        if blocks[node.earliest].depth > blocks[early[n]].depth { early[n] = node.earliest; }
        for v in values(&node.machine) { if blocks[early[v]].depth > blocks[early[n]].depth { early[n] = early[v]; } }
    }
    // Not later than any use, and where it runs the least.
    let mut placed = early.clone();
    for &n in order.iter().rev() {
        if m.nodes[n].machine.inst.is_effect() { continue; }
        let mut late = usize::MAX;
        for &u in &users[n] {
            let mut used_in = |b: usize| late = if late == usize::MAX { b } else { common_dominator(blocks, late, b) };
            match m.nodes[u].machine.inst {
                // At the end of the path that it comes from.
                Inst::Phi => for (i, _) in m.nodes[u].machine.uses.iter().enumerate().filter(|(_, o)| o.value() == Some(V(n as u32))) { used_in(blocks[placed[u]].preds[i]); },
                _ => used_in(placed[u]),
            }
        }
        // A value that is used where what it is made of isn't there.
        if !dominates(blocks, early[n], late) {
            debug_assert!(false, "bad graph: v{n} {:?} can't come before B{} and is used in B{late}", m.nodes[n].machine, early[n]);
            return Err("bad graph");
        }
        // PhaseCFG::insert_anti_dependences
        if let Some(reads) = m.nodes[n].reads {
            let writers: Vec<Writer> = m.writers.get(&reads.state).into_iter().flatten().copied().filter(|w| w.alias.overlaps(reads.alias)).collect();
            late = raise_above_writers(blocks, early[n], late, &writers);
            // Not further down than before those in the same block.
            anti_dependences.push((n, writers));
        }
        // hoist_to_cheaper_block
        let (mut best, mut b) = (late, late);
        while b != early[n] {
            b = blocks[b].idom;
            if blocks[b].frequency < blocks[best].frequency * 0.9999 { best = b; }
        }
        placed[n] = best;
    }
    for (n, writers) in anti_dependences {
        for w in writers { if let Some(node) = w.node { if placed[node] == placed[n] { m.nodes[node].after.push(n); } } }
    }
    Ok(placed)
}

/// PhaseCFG::implicit_null_check: if a block ends with a test for null, and null goes to an
/// uncommon trap, the first access of the object can do without the test. It comes to the end of
/// the block, and where it faults the code goes on at the trap. Gives this access.
fn implicit_null_check(m: &mut Matched, placed: &mut [usize], block: usize) -> Option<usize> {
    let &end = m.pinned[block].last()?;
    let Inst::Branch(Comparison { of: Compared::Signed { w: true }, with: With::Immediate(0) }, test) = m.nodes[end].machine.inst else { return None };
    let tested = m.nodes[end].machine.uses[0].value()?;
    if m.nodes[tested.idx()].kind != Some(Kind::Ref) { return None; }
    let null = match test { Test::Eq => 0, Test::Ne => 1, _ => return None };
    let [null_block, object_block] = [null, 1 - null].map(|i| m.blocks[block].succs[i]);
    let ends_with_trap = m.pinned[null_block].last().is_some_and(|&n| matches!(m.nodes[n].machine.inst, Inst::Trap(_)));
    if !ends_with_trap || m.blocks[null_block].preds.len() != 1 || m.blocks[object_block].preds.len() != 1 { return None; }

    let is_there = |b: usize| dominates(&m.blocks, b, block);
    let is_free = |control: usize| control == object_block || is_there(control);
    // Behind casts it is still the same value. But one that needs another test, for a class, says
    // what the object has.
    let origin = |mut v: V| loop {
        let node = &m.nodes[v.idx()];
        match (node.machine.inst, node.machine.uses.first().and_then(|u| u.value())) {
            (Inst::Copy(Kind::Ref), Some(from)) if is_free(node.control) => v = from,
            _ => return v,
        }
    };
    let object = origin(tested);
    let can_replace_test = |&n: &usize| {
        let node = &m.nodes[n];
        let base = match node.machine.inst {
            Inst::Load(_, at) | Inst::Store(_, at, _) if at.base && !at.index && (0..NULL_PAGE as i64).contains(&at.disp) => 0,
            Inst::WithMemory(_, at) if at.base && !at.index && (0..NULL_PAGE as i64).contains(&at.disp) => 1,
            Inst::IsInstance(_) => 0,
            _ => return None,
        };
        if origin(node.machine.uses[base].value()?) != object || !dominates(&m.blocks, object_block, placed[n]) { return None; }
        if !is_free(node.control) || !is_there(node.earliest) { return None; }
        let others = node.machine.uses.iter().enumerate().filter(|&(i, _)| i != base).filter_map(|(_, u)| u.value());
        if !others.map(|v| v.idx()).chain(node.after.iter().copied()).all(|other| is_there(placed[other])) { return None; }
        if let Inst::Store(..) = node.machine.inst {
            // Not further than from the next block, and not past where the interpreter could go on.
            if placed[n] != object_block || m.pinned[object_block].iter().any(|&p| m.nodes[p].machine.has_debug_info()) { return None; }
        }
        Some((m.blocks[placed[n]].depth, n, base))
    };
    let (_, best, base) = (0..m.nodes.len()).filter_map(|n| can_replace_test(&n)).min()?;
    m.nodes[best].machine.uses[base] = Operand::Value(tested);
    m.nodes[best].control = block;
    placed[best] = block;
    m.nodes[end].machine = Machine::new(Inst::NullCheck { null }, None, Uses::new());
    Some(best)
}

/// raise_LCA_above_marks: from the block of the load no way that comes from `early` leads
/// past something that overwrites what it reads.
fn raise_above_writers(blocks: &[Block], early: usize, late: usize, writers: &[Writer]) -> usize {
    let mut late = late;
    loop {
        if late == early { return late; }
        let mut is_between = vec![false; blocks.len()];
        let mut todo = vec![late];
        while let Some(b) = todo.pop() {
            for &p in blocks[b].preds.iter().filter(|_| b != early) { if !std::mem::replace(&mut is_between[p], true) { todo.push(p); } }
        }
        let Some(w) = writers.iter().find(|w| is_between[w.block] && w.block != late) else { return late };
        late = common_dominator(blocks, late, w.block);
    }
}

/// All nodes, each behind its operands, but for phis.
fn operands_first(m: &Matched) -> Vec<usize> {
    let mut order = Vec::with_capacity(m.nodes.len());
    let mut is_known = vec![false; m.nodes.len()];
    for first in 0..m.nodes.len() {
        visit(first, &mut is_known, &mut order, |n| {
            let node = &m.nodes[n];
            if node.machine.inst == Inst::Phi { vec![] } else { values(&node.machine).chain(node.after.iter().copied()).collect() }
        });
    }
    order
}

/// Depth first, without recursion.
fn visit(first: usize, is_known: &mut [bool], order: &mut Vec<usize>, before: impl Fn(usize) -> Vec<usize>) {
    if std::mem::replace(&mut is_known[first], true) { return; }
    let mut stack = vec![(first, before(first).into_iter())];
    while let Some((n, rest)) = stack.last_mut() {
        match rest.next() {
            Some(next) => if !std::mem::replace(&mut is_known[next], true) { stack.push((next, before(next).into_iter())); },
            None => { order.push(*n); stack.pop(); }
        }
    }
}

/// PhaseCFG::schedule_local. What only later blocks need comes last, so that it isn't kept in
/// a register for longer than necessary. `null_check`: comes last of all.
fn order_block(m: &Matched, users: &[Vec<usize>], placed: &[usize], block: usize, members: &[usize], null_check: Option<usize>) -> Vec<usize> {
    let mut is_known = vec![true; m.nodes.len()];
    for &n in members { is_known[n] = Some(n) == null_check; }
    // By the value that a loop goes on with, where it replaces that of a phi: the other users
    // of the phi in this block. They come first, so that both can have the same register.
    let mut before: fxhash::FxHashMap<usize, Vec<usize>> = Default::default();
    for &n in members {
        for &phi in users[n].iter().filter(|&&u| m.nodes[u].machine.inst == Inst::Phi) {
            if !values(&m.nodes[n].machine).any(|v| v == phi) { continue; }
            let others = users[phi].iter().copied().filter(|&u| u != n && placed[u] == block && !is_known[u] && is_free_before(m, placed, u, n, block));
            before.entry(n).or_default().extend(others);
        }
    }
    let mut order = vec![];
    let needs = |n: usize| -> Vec<usize> { before.get(&n).into_iter().flatten().copied().chain(m.nodes[n].after.iter().copied()).chain(values(&m.nodes[n].machine)).collect() };
    let (end, pinned) = m.pinned[block].split_last().expect("the end of a block");
    // Behind a call that ends the block only the ways on from it are left: all others come
    // before it and its arguments on the stack.
    let last = matches!(m.nodes[*end].machine.inst, Inst::Catch { .. })
        .then(|| pinned[..pinned.len() - 1].iter().rposition(|&p| !matches!(m.nodes[p].machine.inst, Inst::StoreArgument(_))).map_or(0, |p| p + 1));
    for (i, &p) in pinned.iter().enumerate() {
        if last == Some(i) { for &n in members { visit(n, &mut is_known, &mut order, needs); } }
        // Nothing comes between the arguments of a call that are on the stack already: it could
        // need the same words of the frame.
        let stays_with_next = |p: &&usize| matches!(m.nodes[**p].machine.inst, Inst::StoreArgument(_));
        let group = pinned[i..].iter().take_while(stays_with_next).count();
        for &p in pinned[i..].iter().take(group + 1) {
            if m.nodes[p].machine.inst != Inst::Phi { for n in needs(p) { visit(n, &mut is_known, &mut order, needs); } }
        }
        order.push(p);
    }
    // What another one needs comes right before that. "Schedule IV increment last": all that uses
    // the phi has to come before it, but not at once.
    let is_member = |u: usize| u != *end && placed[u] == block && m.nodes[u].machine.inst != Inst::Phi;
    let is_first = |n: usize| m.nodes[n].machine.inst.is_effect() || !users[n].iter().any(|&u| is_member(u)) && users[n].iter().any(|&u| u != *end);
    let mut firsts: Vec<_> = members.iter().copied().filter(|&n| is_first(n)).collect();
    firsts.sort_by_key(|n| before.get(n).map_or(0, |others| 1 + others.len()));
    for n in firsts { visit(n, &mut is_known, &mut order, needs); }
    // Users that are left out have no use themselves but for the end.
    for &n in members { if users[n].iter().any(|&u| u != *end) { visit(n, &mut is_known, &mut order, needs); } }
    for n in needs(*end).into_iter().chain(null_check.into_iter().flat_map(needs)) { visit(n, &mut is_known, &mut order, needs); }
    order.extend(null_check);
    order.push(*end);
    order
}

/// Whether `n` can come before `other`: it needs neither that, by way of nodes in the block, nor
/// something that stays where it is.
fn is_free_before(m: &Matched, placed: &[usize], n: usize, other: usize, block: usize) -> bool {
    let mut todo = vec![n];
    let mut seen = fxhash::FxHashSet::default();
    while let Some(n) = todo.pop() {
        if n == other { return false; }
        let inst = m.nodes[n].machine.inst;
        if placed[n] != block || matches!(inst, Inst::Phi | Inst::Param(..)) || !seen.insert(n) { continue; }
        if inst.is_effect() || !m.nodes[n].after.is_empty() { return false; }
        todo.extend(values(&m.nodes[n].machine));
    }
    true
}
