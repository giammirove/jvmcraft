//! Loop optimizations (share/opto/loopnode.cpp, loopopts.cpp and loopPredicate.cpp): tests that
//! an earlier one has answered, loops that count, and checks that are done once before a loop.
//! Unlike in HotSpot a value has no place of its own in the graph: it can be wherever its inputs
//! are there.

use super::graph::{Cell, Extra, Graph, NodeId, Op, Test};
use super::ideal::{integer_math, test_result};
use super::memory::{BASE, CONTROL, MEMORY, OFFSET, VALUE};
use super::parse::NEVER;
use super::types::{Kind, Type};
use super::unroll::{self, find_late, Progress};
use crate::compiler::ci::Ci;
use crate::compiler::runtime::vm_calls::TrapReason;
use crate::compiler::Bailout;
use fxhash::{FxHashMap as HashMap, FxHashSet as HashSet};
use smallvec::SmallVec;

const NONE: NodeId = NodeId::NONE;

/// ConditionalMoveLimit
const MOST_SPECULATIVE: usize = 3;
/// PROB_UNLIKELY_MAG(3), and BlockLayoutMinDiamondPercentage by 110: a branch that goes the other
/// way less often is left to the processor's prediction.
const INFREQUENT: f32 = 1e-3;
const INFREQUENT_IN_LOOP: f32 = 20.0 / 110.0;
/// Of what takes a few cycles against the 15 to 20 of a wrong prediction.
const INFREQUENT_OF_FLOATS: f32 = 0.05;

/// A value with more users than this isn't looked at for what tests say of it.
const MOST_USERS: usize = 100;

/// LoopOptsCount
const MOST_ROUNDS: usize = 43;

/// The inputs of a loop's head, and of its phis.
pub(super) const ENTRY: usize = 1;
pub(super) const BACK: usize = 2;

/// What is known of a loop that counts (CountedLoopNode).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct CountedLoop {
    pub(super) part: Part,
    /// So many iterations are done in one (unrolled_count).
    pub(super) copies: u32,
    /// So many invariant tests are decided before it (unswitch_count).
    pub(super) unswitched: u8,
}

impl CountedLoop { pub(super) fn new(part: Part, copies: u32) -> Self { CountedLoop { part, copies, unswitched: 0 } } }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Part {
    Normal,
    /// It ends before the limit: a post loop does the rest.
    /// A main loop whose iterations work on vectors, before it is split itself. The part that
    /// comes behind it then does what is left with single vectors.
    Vector,
    Main,
    Post,
}

/// Such a loop: `do { .. i += stride } while (i < limit)`, or `i > limit` if it counts down.
#[derive(Copy, Clone, Debug)]
pub(super) struct Counter {
    pub(super) phi: NodeId,
    pub(super) init: NodeId,
    pub(super) stride: i64,
    pub(super) limit: NodeId,
}

/// PhaseIdealLoop::build_and_optimize, as long as it finds something.
pub(super) fn optimize(g: &mut Graph, vm: &Ci) -> Result<(), Bailout> {
    // For x86-64 it isn't worth the code: as in HotSpot, only counted loops are unrolled.
    let mut unrolls_others = cfg!(target_family = "wasm");
    for _ in 0..MOST_ROUNDS {
        merge_back_edges(g);
        let mut l = Loops::find(g);
        l.remove_parse_predicates(g);
        let mut changed = l.remove_dominated_tests(g);
        let mut i = 0;
        while i < l.order.len() {
            let nodes = g.nodes.len();
            changed |= l.conditional_move(g, l.order[i]) || l.combine_branches(g, l.order[i]);
            // There is a new region.
            if g.nodes[nodes..].iter().any(|n| n.op.is_cfg()) { (l, i) = (Loops::find(g), 0); } else { i += 1; }
        }
        for i in 0..l.loops.len() { changed |= l.make_counted(g, i); }
        // The inner ones first.
        for i in (0..l.loops.len()).rev() { changed |= l.predicate(g, i); }
        if !changed { changed = l.split_loads(g); }
        // The inner ones first, as a store can leave several.
        if !changed { for i in (0..l.loops.len()).rev() { changed |= l.move_stores_behind(g, i); } }
        if !changed { for i in 0..l.loops.len() { changed |= l.reassociate_invariants(g, i); } }
        if !changed {
            // iteration_split, of each loop once.
            let mut is_stale = false;
            for head in l.loops.iter().map(|l| l.head).collect::<Vec<_>>() {
                if std::mem::take(&mut is_stale) { l = Loops::find(g); }
                let Some(index) = l.loops.iter().position(|l| l.head == head) else { continue };
                let progress = unroll::transform(g, &mut l, index, vm);
                is_stale = progress != Progress::None;
                changed |= is_stale;
                if progress == Progress::EndOfRound { break; }
            }
        }
        // What doesn't count by now never will.
        if !changed && std::mem::take(&mut unrolls_others) {
            for head in l.loops.iter().map(|l| l.head).collect::<Vec<_>>() {
                while unroll::unroll_uncounted(g, &l, head) { (l, changed) = (Loops::find(g), true); }
            }
        }
        if !changed { break; }
        g.optimize_changed()?;
        g.remove_useless();
        g.verify();
    }
    // Compile::cleanup_parse_predicates
    retain_parse_predicates(g, |_| false);
    g.finish_loops()?;
    g.remove_useless();
    Ok(())
}

fn retain_parse_predicates(g: &mut Graph, is_useful: impl Fn(NodeId) -> bool) {
    let one = g.int(1);
    for n in (0..g.nodes.len() as u32).map(NodeId) { if g.op(n) == Op::ParsePredicate && !is_useful(n) { g.replace(n, one); } }
}

/// IdealLoopTree::merge_many_backedges: one way back for each loop.
fn merge_back_edges(g: &mut Graph) {
    for head in (0..g.nodes.len() as u32).map(NodeId) {
        if g.op(head) != Op::Loop || g.node(head).ins.len() <= BACK + 1 { continue; }
        let merge = |g: &mut Graph, n: NodeId, op: Op, first: NodeId, ty: Type| {
            let ins: Vec<_> = std::iter::once(first).chain(g.node(n).ins[BACK..].iter().copied()).collect();
            g.forget(n);
            for i in (BACK + 1..ins.len() + 1).rev() { g.delete_input(n, i); }
            let merged = g.add(op, &ins, ty);
            g.set_input(n, BACK, merged);
            g.enqueue(merged);
            g.enqueue(n);
            merged
        };
        let region = merge(g, head, Op::Region, NONE, Type::Control);
        for phi in phis_of(g, head) { let ty = g.node(phi).declared; merge(g, phi, Op::Phi, region, ty); }
    }
}

pub(super) fn phis_of(g: &Graph, region: NodeId) -> Vec<NodeId> { g.outs(region).iter().copied().filter(|&o| g.op(o) == Op::Phi).collect() }

/// Another input of a node of the complete graph (PhaseIterGVN::replace_input_of).
pub(super) fn rewire(g: &mut Graph, n: NodeId, i: usize, to: NodeId) {
    g.forget(n);
    g.set_input(n, i, to);
    // What was known of a phi came from its inputs.
    if g.op(n) == Op::Phi { g.nodes[n.idx()].ty = g.node(n).declared; }
    g.enqueue(n);
}
/// A control node of the complete graph.
pub(super) fn add_control(g: &mut Graph, op: Op, ins: &[NodeId]) -> NodeId {
    let n = g.add(op, ins, if op == Op::If { Type::Paths([true, true]) } else { Type::Control });
    g.enqueue(n);
    n
}
pub(super) fn add_branch(g: &mut Graph, control: NodeId, condition: NodeId, probability: f32, count: f32) -> (NodeId, NodeId) {
    let n = add_control(g, Op::If, &[control, condition]);
    g.nodes[n.idx()].extra = Extra::Branch { probability, count };
    (add_control(g, Op::IfProj(true), &[n]), add_control(g, Op::IfProj(false), &[n]))
}
pub(super) fn compare(g: &mut Graph, op: Op, test: Test, x: NodeId, y: NodeId) -> NodeId {
    let cmp = g.make(op, &[NONE, x, y], Type::CC);
    g.make(Op::Bool(test), &[NONE, cmp], Type::BOOL)
}
fn negated(g: &mut Graph, condition: NodeId) -> NodeId {
    if let Op::Bool(test) = g.op(condition) {
        let cmp = g.input(condition, 1);
        return g.make(Op::Bool(test.negate()), &[NONE, cmp], Type::BOOL);
    }
    let zero = g.int(0);
    compare(g, Op::Cmp(Kind::Int), Test::Eq, condition, zero)
}

pub(super) fn remove_poll(g: &mut Graph, n: NodeId) {
    let at = g.node(g.root).ins.iter().position(|&r| r == n).expect("a poll is kept by the root");
    let (root, control) = (g.root, g.input(n, 0));
    g.delete_input(root, at);
    for user in g.outs(n).to_vec() {
        for i in 0..g.node(user).ins.len() { if g.input(user, i) == n { rewire(g, user, i, control); } }
    }
}

/// The trap that a way goes to, and the region before it if others go there
/// (ProjNode::is_uncommon_trap_proj).
pub(super) fn trap_behind(g: &Graph, way: NodeId) -> Option<(NodeId, Option<NodeId>, TrapReason)> {
    let next = |n: NodeId| { let mut all = g.outs(n).iter().copied().filter(|&o| g.op(o).is_cfg()); all.next().filter(|_| all.next().is_none()) };
    let first = next(way)?;
    let (trap, region) = if g.op(first) == Op::Region { (next(first)?, Some(first)) } else { (first, None) };
    let Extra::Trap(reason, _) = g.node(trap).extra else { return None };
    Some((trap, region, reason))
}

/// Node::depends_only_on_test: a value that needs what a test has shown, and not that the
/// others before it were passed.
pub(super) fn depends_only_on_test(g: &Graph, n: NodeId) -> bool { !is_pinned(g, n) && needs_test(g.op(n)) }
fn needs_test(op: Op) -> bool { matches!(op, Op::Cast(_)) || matches!(op, Op::Load(_, alias) if alias != super::graph::Alias::RAW) }
pub(super) fn is_pinned(g: &Graph, n: NodeId) -> bool { matches!(g.node(n).extra, Extra::Pinned) }
/// Node::pin_array_access_node: a value gets `region` as its control, where ways with the test that
/// it needs meet. When only one of them is left, it must not go with another test there.
pub(super) fn pin(g: &mut Graph, n: NodeId, region: NodeId) {
    if needs_test(g.op(n)) {
        g.forget(n);
        g.nodes[n.idx()].extra = Extra::Pinned;
    }
    rewire(g, n, 0, region);
}

/// The place of control that isn't reached.
pub(super) const UNREACHED: usize = usize::MAX;

pub(super) struct LoopInfo { pub(super) head: NodeId, pub(super) parent: Option<usize> }

/// The control nodes with their dominators, and the loops (build_loop_tree and Dominators).
pub(super) struct Loops {
    /// In reverse post-order.
    pub(super) order: Vec<NodeId>,
    /// By node: its place in `order`.
    number: Vec<usize>,
    /// By place.
    pub(super) preds: Vec<SmallVec<[usize; 2]>>,
    pub(super) idom: Vec<usize>,
    depth: Vec<usize>,
    pub(super) innermost: Vec<Option<usize>>,
    /// The outer ones first.
    pub(super) loops: Vec<LoopInfo>,
    /// The deepest control that a value needs.
    early: HashMap<NodeId, NodeId>,
    /// New control nodes, by the old one that they are right behind.
    behind: HashMap<NodeId, NodeId>,
}

impl Loops {
    pub(super) fn find(g: &Graph) -> Self {
        // Depth first, without recursion.
        let mut number = vec![UNREACHED; g.nodes.len()];
        // With how many of its users are still to be looked at.
        let (mut order, mut stack) = (vec![], vec![(g.start, g.outs(g.start).len())]);
        number[g.start.idx()] = 0;
        while let Some((n, rest)) = stack.last_mut() {
            if *rest == 0 { order.push(*n); stack.pop(); continue; }
            *rest -= 1;
            let next = g.outs(*n)[*rest];
            if g.op(next).is_cfg() && g.op(next) != Op::Root && number[next.idx()] == UNREACHED { number[next.idx()] = 0; stack.push((next, g.outs(next).len())); }
        }
        order.reverse();
        for (i, n) in order.iter().enumerate() { number[n.idx()] = i; }
        let preds: Vec<SmallVec<[usize; 2]>> = order.iter().map(|&n| {
            let ins = &g.node(n).ins;
            let from = if g.op(n).is_region() { &ins[1..] } else if n == g.start { &[] } else { &ins[..1] };
            from.iter().map(|p| number[p.idx()]).filter(|&p| p != UNREACHED).collect()
        }).collect();

        let mut idom = vec![usize::MAX; order.len()];
        idom[0] = 0;
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for b in 1..order.len() {
                let mut common = usize::MAX;
                for &p in preds[b].iter().filter(|&&p| idom[p] != usize::MAX) {
                    if common == usize::MAX { common = p; continue; }
                    let mut other = p;
                    while common != other { if common > other { common = idom[common]; } else { other = idom[other]; } }
                }
                changed |= std::mem::replace(&mut idom[b], common) != common;
            }
        }
        let mut depth = vec![0; order.len()];
        for b in 1..order.len() { depth[b] = depth[idom[b]] + 1; }

        let mut innermost: Vec<Option<usize>> = vec![None; order.len()];
        let mut loops: Vec<LoopInfo> = vec![];
        for head in 0..order.len() {
            if g.op(order[head]) != Op::Loop { continue; }
            let index = loops.len();
            loops.push(LoopInfo { head: order[head], parent: innermost[head] });
            innermost[head] = Some(index);
            let (mut is_inside, mut todo) = (vec![false; order.len()], vec![number[g.input(order[head], BACK).idx()]]);
            is_inside[head] = true;
            while let Some(b) = todo.pop() {
                if !std::mem::replace(&mut is_inside[b], true) { innermost[b] = Some(index); todo.extend(preds[b].iter().copied()); }
            }
        }
        Loops { order, number, preds, idom, depth, innermost, loops, early: HashMap::default(), behind: HashMap::default() }
    }

    pub(super) fn place(&self, control: NodeId) -> usize { self.number[self.behind.get(&control).copied().unwrap_or(control).idx()] }
    fn dominates(&self, a: NodeId, b: NodeId) -> bool {
        let (a, mut b) = (self.place(a), self.place(b));
        while self.depth[b] > self.depth[a] { b = self.idom[b]; }
        a == b
    }
    pub(super) fn common_dominator(&self, mut a: usize, mut b: usize) -> usize {
        while a != b { if self.depth[a] >= self.depth[b] { a = self.idom[a]; } else { b = self.idom[b]; } }
        a
    }
    pub(super) fn is_in_loop(&self, control: NodeId, index: usize) -> bool {
        std::iter::successors(self.innermost[self.place(control)], |&i| self.loops[i].parent).any(|i| i == index)
    }

    /// PhaseIdealLoop::get_early_ctrl: the deepest control node that a value has to be below.
    fn early(&mut self, g: &Graph, n: NodeId) -> NodeId {
        let mut todo = vec![n];
        while let Some(&n) = todo.last() {
            if self.early.contains_key(&n) { todo.pop(); continue; }
            let node = g.node(n);
            let ins: &[NodeId] = match node.op {
                op if op.is_cfg() => { self.early.insert(n, n); continue; }
                // A store stays at its control.
                Op::Phi | Op::Store(..) => &node.ins[..1],
                _ => &node.ins,
            };
            let missing: Vec<_> = ins.iter().copied().filter(|i| i.is_some() && !self.early.contains_key(i)).collect();
            if !missing.is_empty() { todo.extend(missing); continue; }
            let deepest = ins.iter().filter(|i| i.is_some()).map(|i| self.early[i]).max_by_key(|&c| self.depth[self.place(c)]).unwrap_or(g.start);
            self.early.insert(n, deepest);
        }
        self.early[&n]
    }
    /// Whether it is there before control gets to `control`.
    fn is_known_at(&mut self, g: &Graph, n: NodeId, control: NodeId) -> bool { let early = self.early(g, n); self.dominates(early, control) }
    /// is_invariant
    pub(super) fn is_invariant(&mut self, g: &Graph, n: NodeId, index: usize) -> bool { let early = self.early(g, n); !self.is_in_loop(early, index) }

    /// What an earlier test says of a condition at `control`, and the way behind that test.
    fn answer(&self, g: &Graph, condition: NodeId, control: NodeId) -> Option<(bool, NodeId)> {
        if !condition.is_some() || g.ty(condition).is_constant() || g.op(condition) == Op::ParsePredicate { return None; }
        let mut conditions = vec![(condition, false)];
        if let Op::Bool(test) = g.op(condition) {
            conditions.extend(g.outs(g.input(condition, 1)).iter().filter(|&&o| g.op(o) == Op::Bool(test.negate())).map(|&o| (o, true)));
        }
        for (condition, is_negated) in conditions {
            for &branch in g.outs(condition).iter().filter(|&&o| g.op(o) == Op::If && self.number.get(o.idx()).is_some_and(|&n| n != UNREACHED)) {
                for which in [true, false] {
                    let Some(way) = g.projection_of_branch(branch, which) else { continue };
                    if self.dominates(way, control) { return Some((which != is_negated, way)); }
                }
            }
        }
        self.answer_by_range(g, condition, control)
    }
    /// What earlier comparisons of an int with constants say of another one with a constant. HotSpot
    /// does this for two tests in a row (fold_compares); here they can be anywhere above. The way
    /// is that behind the last of those tests.
    fn answer_by_range(&self, g: &Graph, condition: NodeId, control: NodeId) -> Option<(bool, NodeId)> {
        let int = Kind::Int;
        // A comparison of `x + offset` with a constant.
        let parts = |cmp: NodeId| {
            if !matches!(g.op(cmp), Op::Cmp(Kind::Int) | Op::CmpU(Kind::Int)) { return None; }
            let (v, with) = (g.input(cmp, 1), g.constant(g.input(cmp, 2))?);
            let offset = if g.op(v) == Op::Add(int) { g.constant(g.input(v, 2)) } else { None };
            Some(if let Some(offset) = offset { (g.input(v, 1), offset, with) } else { (v, 0, with) })
        };
        let Op::Bool(test) = g.op(condition) else { return None };
        let asked = g.input(condition, 1);
        let (x, offset, _) = parts(asked)?;
        let known = g.ty(x).as_range()?;
        if known.constant().is_some() || g.outs(x).len() > MOST_USERS { return None; }

        let (mut lo, mut hi, mut last) = (known.lo, known.hi, None);
        let sums = g.outs(x).iter().copied().filter(|&o| g.op(o) == Op::Add(int) && g.input(o, 1) == x && g.constant(g.input(o, 2)).is_some());
        for cmp in std::iter::once(x).chain(sums).flat_map(|v| g.outs(v)).copied() {
            let Some((_, offset, with)) = parts(cmp).filter(|p| p.0 == x) else { continue };
            for &is in g.outs(cmp) {
                let Op::Bool(test) = g.op(is) else { continue };
                for &branch in g.outs(is).iter().filter(|&&o| g.op(o) == Op::If && self.number.get(o.idx()).is_some_and(|&n| n != UNREACHED)) {
                    for which in [true, false] {
                        let Some(way) = g.projection_of_branch(branch, which).filter(|&w| self.dominates(w, control)) else { continue };
                        let test = if which { test } else { test.negate() };
                        let (from, to) = match (g.op(cmp), test) {
                            // It is in [0, with), and so nothing overflows here if both ends are ints.
                            (Op::CmpU(_), Test::Lt) if with > 0 => (-offset, with - 1 - offset),
                            (Op::CmpU(_), _) => continue,
                            // The sum can overflow.
                            _ if offset != 0 => continue,
                            (_, Test::Lt) => (int.min(), with - 1), (_, Test::Le) => (int.min(), with),
                            (_, Test::Gt) => (with + 1, int.max()), (_, Test::Ge) => (with, int.max()),
                            (_, Test::Eq) => (with, with), (_, Test::Ne) => continue,
                        };
                        if from < int.min() || to > int.max() || from <= lo && to >= hi { continue; }
                        (lo, hi) = (lo.max(from), hi.min(to));
                        if last.is_none_or(|last| self.dominates(last, way)) { last = Some(way); }
                    }
                }
            }
        }
        let way = last.filter(|_| lo <= hi)?;
        let range = |ty: Type| ty.as_range().expect("an int");
        let v = integer_math(Op::Add(int), int, range(Type::range(int, lo, hi, 0)), range(Type::int(offset as i32)));
        let holds = test_result(test, super::ideal::compare(g.op(asked), v, g.ty(g.input(asked, 2))))?;
        Some((holds, way))
    }

    /// eliminate_useless_parse_predicates: those of loops that aren't there any more.
    fn remove_parse_predicates(&self, g: &mut Graph) {
        let useful: HashSet<NodeId> = self.loops.iter().flat_map(|l| self.parse_predicates(g, l.head)).flatten().map(|branch| g.input(branch, 1)).collect();
        retain_parse_predicates(g, |n| useful.contains(&n));
    }

    /// IfNode::dominated_by, and dominated_by of loopopts.cpp for all tests.
    fn remove_dominated_tests(&mut self, g: &mut Graph) -> bool {
        let mut changed = false;
        for i in 0..self.order.len() {
            let n = self.order[i];
            if g.op(n) != Op::If { continue; }
            let Some((value, way)) = self.answer(g, g.input(n, 1), g.input(n, 0)) else { continue };
            self.answer_test(g, n, value, way);
            changed = true;
        }
        changed
    }
    /// PhaseIdealLoop::dominated_by: a test has the result `value`, as `way` shows.
    fn answer_test(&mut self, g: &mut Graph, branch: NodeId, value: bool, way: NodeId) {
        if let Some(taken) = g.projection_of_branch(branch, value) {
            for user in g.outs(taken).to_vec() { if depends_only_on_test(g, user) && g.input(user, 0) == taken { rewire(g, user, 0, way); } }
        }
        let value = g.int(value as i32);
        rewire(g, branch, 1, value);
        self.early.clear();
    }

    /// PhaseIdealLoop::split_thru_phi for loads: one of a memory that comes from several paths is a phi
    /// of values, if that of a path is known. So a loop keeps what it has stored in a register.
    fn split_loads(&mut self, g: &mut Graph) -> bool {
        let mut changed = false;
        for at in 1..self.order.len() {
            let region = self.order[at];
            if !g.op(region).is_region() { continue; }
            let above = self.order[self.idom[at]];
            for memory in phis_of(g, region) {
                if !matches!(g.node(memory).declared, Type::Memory(_)) { continue; }
                for load in g.outs(memory).to_vec() {
                    if matches!(g.op(load), Op::Load(..)) && !is_pinned(g, load) { changed |= self.split_load(g, load, memory, above); }
                }
            }
        }
        changed
    }
    fn split_load(&mut self, g: &mut Graph, load: NodeId, memory: NodeId, above: NodeId) -> bool {
        let (region, ins, declared) = (g.input(memory, 0), g.node(load).ins.clone(), g.node(load).declared);
        if [CONTROL, BASE, OFFSET].into_iter().any(|i| ins[i].is_some() && !self.is_known_at(g, ins[i], above)) { return false; }
        let (mut values, mut known) = (vec![region], vec![]);
        for path in 1..g.node(region).ins.len() {
            let mut of_path = ins.clone();
            of_path[MEMORY] = g.input(memory, path);
            let first_new = g.nodes.len();
            let value = g.make(g.op(load), &of_path, declared);
            if value.idx() < first_new && value != load { known.push(path); }
            values.push(value);
        }
        // Else the load of a loop would only be at its end.
        let is_better = if g.op(region) == Op::Loop { known.contains(&BACK) } else { known.len() > values.len() >> 2 };
        if !is_better {
            for &value in &values[1..] { if value != load && g.op(value) != Op::Dead && g.outs(value).is_empty() { g.remove(value); } }
            return false;
        }
        let phi = g.add(Op::Phi, &values, declared);
        g.enqueue(phi);
        g.replace(load, phi);
        self.early.clear();
        true
    }

    /// IdealLoopTree::reassociate_invariants, of the inner loops that count: from `(x + a) + b` to `x + (a + b)`, if
    /// only `x` changes in the loop. Copies of an iteration often add the same again and again. Constants
    /// aren't moved, as `ideal_add` keeps them outermost.
    fn reassociate_invariants(&mut self, g: &mut Graph, index: usize) -> bool {
        if self.loops.iter().any(|l| l.parent == Some(index)) || counter(g, self.loops[index].head).is_none() { return false; }
        let mut changed = false;
        for n in (0..g.nodes.len() as u32).map(NodeId) { changed |= self.reassociate(g, n, index); }
        changed
    }
    /// IdealLoopTree::reassociate
    fn reassociate(&mut self, g: &mut Graph, n: NodeId, index: usize) -> bool {
        let op = g.op(n);
        let (Op::Add(num) | Op::Sub(num) | Op::Mul(num) | Op::And(num) | Op::Or(num) | Op::Xor(num)) = op else { return false };
        if !num.is_integer() || g.outs(n).is_empty() || self.is_invariant(g, n, index) { return false; }
        let (add, sub) = (Op::Add(num), Op::Sub(num));
        let is_sum = |op| op == add || op == sub;
        let Some(at) = self.find_invariant(g, n, index) else { return false };
        let inner = g.input(n, 3 - at);
        if g.op(inner) != op && !(is_sum(op) && is_sum(g.op(inner))) { return false; }
        let Some(inner_at) = self.find_invariant(g, inner, index) else { return false };
        let (a, b, x) = (g.input(inner, inner_at), g.input(n, at), g.input(inner, 3 - inner_at));
        let new = if is_sum(op) {
            // reassociate_add_sub_cmp: which of the three are subtracted.
            let is_negative = |g: &Graph, n: NodeId, at: usize| g.op(n) == sub && at == 2;
            let is_inner_negative = is_negative(g, n, 3 - at);
            let [no_x, no_a] = [3 - inner_at, inner_at].map(|i| is_negative(g, inner, i) != is_inner_negative);
            let no_b = is_negative(g, n, at);
            let sum = match (no_a, no_b) {
                (false, true) => g.math(sub, num, &[a, b]),
                (true, false) => g.math(sub, num, &[b, a]),
                _ => g.math(add, num, &[a, b]),
            };
            match (no_x, no_a && no_b) {
                (false, false) => g.math(add, num, &[x, sum]),
                (false, true) => g.math(sub, num, &[x, sum]),
                (true, false) => g.math(sub, num, &[sum, x]),
                (true, true) => {
                    let zero = g.integer(num, 0);
                    let sum = g.math(sub, num, &[zero, sum]);
                    g.math(sub, num, &[sum, x])
                }
            }
        } else {
            let both = g.math(op, num, &[a, b]);
            g.math(op, num, &[x, both])
        };
        if new == n { return false; }
        g.replace(n, new);
        true
    }
    /// The only input that doesn't change in the loop, if it isn't a constant.
    fn find_invariant(&mut self, g: &Graph, n: NodeId, index: usize) -> Option<usize> {
        let at = match [1, 2].map(|i| self.is_invariant(g, g.input(n, i), index)) { [true, false] => 1, [false, true] => 2, _ => return None };
        g.constant(g.input(n, at)).is_none().then_some(at)
    }

    /// PhaseIdealLoop::try_move_store_after_loop, for the last store to a part of the memory in an iteration.
    fn move_stores_behind(&mut self, g: &mut Graph, index: usize) -> bool {
        let head = self.loops[index].head;
        let mut changed = false;
        for phi in phis_of(g, head) {
            if !matches!(g.node(phi).declared, Type::Memory(_)) { continue; }
            let store = g.input(phi, BACK);
            changed |= self.move_store_behind(g, index, phi, store);
        }
        changed
    }
    /// The next iteration stores to the same place, so if nothing in the loop looks at it, only the store
    /// of the last one counts.
    fn move_store_behind(&mut self, g: &mut Graph, index: usize, phi: NodeId, store: NodeId) -> bool {
        const MOST_STATES: usize = 10;
        let head = self.loops[index].head;
        if !matches!(g.op(store), Op::Store(..)) || self.innermost[self.place(g.input(store, 0))] != Some(index) { return false; }
        // Its address: the object, if there is one, and the offset.
        if [BASE, OFFSET].into_iter().any(|i| { let part = g.input(store, i); part.is_some() && !self.is_invariant(g, part, index) }) { return false; }
        // Nothing sees the state before it but other stores.
        let mut states = vec![phi];
        let mut next = 0;
        while next < states.len() {
            for &user in g.outs(states[next]) {
                if user == store || states.contains(&user) { continue; }
                if !matches!(g.op(user), Op::Store(..) | Op::Phi) || states.len() == MOST_STATES { return false; }
                states.push(user);
            }
            next += 1;
        }
        // Where all that sees it is, but the next iteration.
        let (mut at, mut late) = (None, HashMap::default());
        for &user in g.outs(store) {
            if user == phi { continue; }
            if g.op(user) == Op::Phi && g.input(user, 0) == head { return false; }
            find_late(g, self, user, &mut late);
            for i in (0..g.node(user).ins.len()).filter(|&i| g.input(user, i) == store) {
                let Some(place) = unroll::place_of_use(g, self, user, i).or(late[&user]).filter(|&p| p != UNREACHED) else { continue };
                at = Some(at.map_or(place, |a| self.common_dominator(a, place)));
            }
        }
        let Some(mut at) = at.filter(|&a| !self.is_in_loop(self.order[a], index)) else { return false };
        // place_outside_loop
        while !self.is_in_loop(self.order[self.idom[at]], index) { at = self.idom[at]; }
        let before = g.input(store, MEMORY);
        rewire(g, phi, BACK, before);
        rewire(g, store, CONTROL, self.order[at]);
        self.early.clear();
        true
    }

    /// PhaseIdealLoop::conditional_move: both values of a branch that is hard to predict are
    /// computed, if that is cheap, and one of them is taken without a jump.
    fn conditional_move(&mut self, g: &mut Graph, region: NodeId) -> bool {
        if g.op(region) != Op::Region { return false; }
        // Nothing may need one of the ways. More of them can meet here, as after `a ? x : b ? y : z`.
        let ways = &g.node(region).ins[..];
        let is_way = |i: usize| matches!(g.op(ways[i]), Op::IfProj(_)) && g.has_one_user(ways[i]);
        let both = |j: usize| (1..j).find(|&i| is_way(i) && is_way(j) && g.input(ways[i], 0) == g.input(ways[j], 0)).map(|i| (i, j));
        let Some((first, second)) = (2..ways.len()).find_map(both) else { return false };
        let (x, y) = (ways[first], ways[second]);
        let (branch, x_is_yes) = (g.input(x, 0), g.op(x) == Op::IfProj(true));
        let condition = g.input(branch, 1);
        let (Op::Bool(_), &Extra::Branch { probability, .. }) = (g.op(condition), &g.node(branch).extra) else { return false };

        let (phis, is_only) = (phis_of(g, region), ways.len() == 3);
        let here = self.innermost[self.place(region)];
        let (mut is_used_in_loop, mut cost, mut late) = (here.is_none(), 0, HashMap::default());
        let is_of_floats = matches!(g.op(g.input(condition, 1)), Op::Cmp(kind) if kind.is_float());
        let mut is_without_jump = false;
        for &phi in &phis {
            // Those of the memory can't be chosen.
            let Some(kind) = g.node(phi).declared.kind() else { return false };
            cost += match kind { Kind::Vector(..) => return false, _ if kind.is_float() && is_of_floats => MOST_SPECULATIVE, _ => 1 };
            is_without_jump |= kind.is_float() && !is_of_floats;
            // What is only computed for one of the ways, and how much of it depends on more of that.
            let mut is_at = |g: &Graph, v: NodeId, way: NodeId| {
                if !v.is_some() || g.ty(v).is_constant() { return false; }
                find_late(g, self, v, &mut late);
                late[&v] == Some(self.place(way))
            };
            for (i, way) in [(first, x), (second, y)] {
                let v = g.input(phi, i);
                if !is_at(g, v, way) { continue; }
                cost += 1;
                for &operand in g.node(v).ins.iter().skip(1) { if is_at(g, operand, way) { cost += MOST_SPECULATIVE; } }
                // LoadN with a DecodeN.
                if matches!(g.op(v), Op::Load(Cell::Narrow, _)) { cost += MOST_SPECULATIVE; }
            }
            for &user in g.outs(phi) {
                let is_encoded = matches!(g.op(user), Op::Store(Cell::Narrow, _)) && g.input(user, VALUE) == phi;
                if matches!(g.op(user), Op::Cmp(_) | Op::CmpU(_)) || is_encoded { cost += MOST_SPECULATIVE; }
                if is_used_in_loop || kind == Kind::Ref { continue; }
                find_late(g, self, user, &mut late);
                let at = if g.op(user).is_cfg() { Some(self.place(user)) } else { late[&user] };
                is_used_in_loop = at.is_some_and(|at| at != UNREACHED && self.is_in_loop(self.order[at], here.expect("a loop")));
            }
        }
        if phis.is_empty() { return false; }
        // Floats that ints choose need no jump here, unlike in HotSpot.
        let most = if is_without_jump { 2 * MOST_SPECULATIVE } else { MOST_SPECULATIVE };
        if phis.len() > 1 && is_of_floats || is_used_in_loop && cost >= most { return false; }
        let infrequent = if !is_used_in_loop { INFREQUENT } else if is_without_jump { INFREQUENT_OF_FLOATS } else { INFREQUENT_IN_LOOP };
        if probability < infrequent || probability > 1.0 - infrequent { return false; }

        for phi in phis {
            let (mut no, mut yes) = (g.input(phi, first), g.input(phi, second));
            if x_is_yes { std::mem::swap(&mut no, &mut yes); }
            let kind = g.node(phi).declared.kind().expect("a value");
            let ty = g.ty(phi);
            let moved = g.make(Op::CMove(kind), &[NONE, condition, no, yes], ty);
            if is_only { g.replace(phi, moved); continue; }
            g.forget(phi);
            g.set_input(phi, first, moved);
            g.delete_input(phi, second);
            g.enqueue(phi);
        }
        if !is_only {
            let merged = g.add(Op::Region, &[NONE, x, y], Type::Control);
            g.forget(region);
            g.set_input(region, first, merged);
            g.delete_input(region, second);
            g.enqueue(merged);
        }
        g.enqueue(region);
        self.early.clear();
        true
    }

    /// `a || b` where numbers are chosen: one branch on both instead of two, if neither is easy to
    /// predict (if-combine of GCC, FoldBranchToCommonDest of LLVM). `either`: where both go if it is so.
    fn combine_branches(&mut self, g: &mut Graph, either: NodeId) -> bool {
        let (Op::Region, &[_, x, y]) = (g.op(either), &g.node(either).ins[..]) else { return false };
        if !g.has_one_user(either) { return false; }
        for (x, y) in [(x, y), (y, x)] {
            let (Op::IfProj(a), Op::IfProj(b)) = (g.op(x), g.op(y)) else { return false };
            let (first, second) = (g.input(x, 0), g.input(y, 0));
            let between = g.input(second, 0);
            if first == second || g.op(between) != Op::IfProj(!a) || g.input(between, 0) != first { continue; }
            if ![x, y, between].iter().all(|&way| g.has_one_user(way)) { return false; }
            let Some(neither) = g.projection_of_branch(second, !b) else { return false };
            // Where they meet again.
            let region = g.outs(either)[0];
            if g.op(region) != Op::Region || g.op(neither) != Op::IfProj(!b) || g.outs(neither) != [region] { return false; }
            let phis = phis_of(g, region);
            if phis.is_empty() || !phis.iter().all(|&p| g.node(p).declared.kind().is_some_and(|k| k.is_float())) { return false; }

            let tested = |n: NodeId, way: bool| {
                let (Op::Bool(test), cmp) = (g.op(g.input(n, 1)), g.input(g.input(n, 1), 1)) else { return None };
                let is_of_ints = matches!(g.op(cmp), Op::Cmp(kind) | Op::CmpU(kind) if !kind.is_float());
                is_of_ints.then_some((if way { test } else { test.negate() }, cmp))
            };
            let (Some(one), Some(other)) = (tested(first, a), tested(second, b)) else { return false };
            let (Extra::Branch { probability: p, count }, Extra::Branch { probability: q, .. }) = (g.node(first).extra.clone(), g.node(second).extra.clone()) else { return false };
            let taken = |p: f32, way: bool| if way { p } else { 1.0 - p };
            let (p, q) = (taken(p, a), taken(q, b));
            let all = p + (1.0 - p) * q;
            if !(INFREQUENT_OF_FLOATS..=1.0 - INFREQUENT_OF_FLOATS).contains(&all) { return false; }
            // What is only computed for the second one.
            let mut late = HashMap::default();
            for n in [other.1, g.input(other.1, 1), g.input(other.1, 2)] {
                if g.ty(n).is_constant() || n == g.input(one.1, 1) { continue; }
                find_late(g, self, n, &mut late);
                if n != other.1 && late[&n] == Some(self.place(between)) { return false; }
            }

            let int = Kind::Int;
            let known = |cmp: NodeId| (g.op(cmp) == Op::Cmp(int)).then(|| g.constant(g.input(cmp, 2))).flatten().map(|c| (g.input(cmp, 1), c as i32));
            let condition = match (known(one.1), known(other.1)) {
                // x == c || x == d, where one bit differs.
                (Some((v, c)), Some((w, d))) if v == w && one.0 == Test::Eq && other.0 == Test::Eq && (c ^ d).count_ones() == 1 => {
                    let (bit, both) = (g.int(c ^ d), g.int(c | d));
                    let set = g.math(Op::Or(int), int, &[v, bit]);
                    let cmp = g.make(Op::Cmp(int), &[NONE, set, both], Type::CC);
                    g.make(Op::Bool(if a { Test::Eq } else { Test::Ne }), &[NONE, cmp], Type::BOOL)
                }
                _ => {
                    let [one, other] = [one, other].map(|(test, cmp)| g.make(Op::Bool(test), &[NONE, cmp], Type::BOOL));
                    let (any, zero) = (g.math(Op::Or(int), int, &[one, other]), g.int(0));
                    let cmp = g.make(Op::Cmp(int), &[NONE, any, zero], Type::CC);
                    g.make(Op::Bool(if a { Test::Ne } else { Test::Eq }), &[NONE, cmp], Type::BOOL)
                }
            };
            g.forget(first);
            g.set_input(first, 1, condition);
            g.nodes[first.idx()].extra = Extra::Branch { probability: taken(all, a), count };
            g.enqueue(first);
            let never = g.int(!b as i32);
            g.forget(second);
            g.set_input(second, 1, never);
            g.enqueue(second);
            self.early.clear();
            return true;
        }
        false
    }

    /// Predicates::Predicates: the branches before a loop that the parser has left to put checks at,
    /// for those of a loop and for those of its limit.
    fn parse_predicates(&self, g: &Graph, head: NodeId) -> [Option<NodeId>; 2] {
        let mut found = [None; 2];
        let mut control = g.input(head, ENTRY);
        while g.op(control) == Op::IfProj(true) {
            let branch = g.input(control, 0);
            let Some((_, _, reason)) = g.projection_of_branch(branch, false).and_then(|p| trap_behind(g, p)) else { break };
            let kind = match reason { TrapReason::Predicate => 0, TrapReason::LoopLimit => 1, _ => break };
            if g.op(g.input(branch, 1)) == Op::ParsePredicate { found[kind].get_or_insert(branch); }
            control = g.input(branch, 0);
        }
        found
    }
    /// create_new_if_for_predicate: a check before that of the parser, which goes to the same
    /// trap. The way on behind it.
    fn insert_check(&mut self, g: &mut Graph, predicate: NodeId, condition: NodeId) -> NodeId {
        let control = g.input(predicate, 0);
        let (yes, no) = add_branch(g, control, condition, 1.0 - NEVER, -1.0);
        rewire(g, predicate, 0, yes);
        let fails = g.projection_of_branch(predicate, false).expect("a way to the trap");
        let (trap, region, _) = trap_behind(g, fails).expect("a trap");
        match region {
            Some(region) => { g.add_input(region, no); g.enqueue(region); }
            None => { let region = add_control(g, Op::Region, &[NONE, fails, no]); rewire(g, trap, 0, region); }
        }
        let place = self.behind.get(&control).copied().unwrap_or(control);
        self.behind.extend([(yes, place), (no, place)]);
        self.early.clear();
        yes
    }

    /// PhaseIdealLoop::is_counted_loop: a loop that ends when a number that grows, or shrinks,
    /// by the same amount in each iteration gets to a limit. It gets the form that `counter`
    /// finds again, and no polls.
    fn make_counted(&mut self, g: &mut Graph, index: usize) -> bool {
        let head = self.loops[index].head;
        if matches!(g.node(head).extra, Extra::Counted(_)) { return false; }
        // loop_exit_control and loop_exit_test
        let mut back = g.input(head, BACK);
        while g.op(back) == Op::SafePoint { back = g.input(back, 0); }
        let Op::IfProj(stays) = g.op(back) else { return false };
        let branch = g.input(back, 0);
        let Op::Bool(test) = g.op(g.input(branch, 1)) else { return false };
        let cmp = g.input(g.input(branch, 1), 1);
        if g.op(cmp) != Op::Cmp(Kind::Int) { return false; }
        let mut test = if stays { test } else { test.negate() };
        let (mut counted, mut limit) = (g.input(cmp, 1), g.input(cmp, 2));
        if self.is_invariant(g, counted, index) { std::mem::swap(&mut counted, &mut limit); test = test.commute(); }
        if !self.is_invariant(g, limit, index) || self.is_invariant(g, counted, index) { return false; }
        // loop_iv_incr: the test can be of the number before it is counted up.
        let is_before = g.op(counted) == Op::Phi && g.input(counted, 0) == head;
        let next = if is_before { g.input(counted, BACK) } else { counted };
        if g.op(next) != Op::Add(Kind::Int) { return false; }
        let (phi, Some(stride)) = (g.input(next, 1), g.constant(g.input(next, 2))) else { return false };
        if stride == 0 || g.op(phi) != Op::Phi || g.input(phi, 0) != head || g.input(phi, BACK) != next || is_before && phi != counted { return false; }
        // condition_stride_ok
        let is_fine = match test { Test::Eq => false, Test::Ne => stride.abs() == 1, Test::Lt | Test::Le => stride > 0, Test::Gt | Test::Ge => stride < 0 };
        if !is_fine { return false; }

        // A loop that counts down is this one in the mirror.
        let init = g.input(phi, ENTRY);
        let (Some(first), Some(last)) = (g.ty(init).as_range(), g.ty(limit).as_range()) else { return false };
        let (up, most, by) = (stride > 0, i32::MAX as i64 + (stride < 0) as i64, stride.abs());
        let mirror = |lo: i64, hi: i64| if up { (lo, hi) } else { (-hi, -lo) };
        let ((init_lo, init_hi), (limit_lo, limit_hi)) = (mirror(first.lo, first.hi), mirror(last.lo, last.hi));
        if init_lo > most - by || is_before && test != Test::Ne && init_hi > most - by { return false; }
        let correction = if is_before { by } else { 0 } + matches!(test, Test::Le | Test::Ge) as i64;
        // The number never overflows: limit + correction - 1 + stride <= MAX.
        let highest = most - (by - 1) - correction;
        if limit_lo > highest { return false; }
        let [_, predicate] = self.parse_predicates(g, head);
        let mut checks = vec![];
        if limit_hi > highest {
            let bound = g.int(if up { highest } else { -highest } as i32);
            checks.push((if up { Test::Le } else { Test::Ge }, limit, bound));
        }
        // And there is an iteration that the limit allows, if the first one could overflow.
        if init_hi >= limit_lo && (test == Test::Ne || init_hi > most - by) {
            let before = if up { Test::Lt } else { Test::Gt };
            let is_less = compare(g, Op::Cmp(Kind::Int), before, init, limit);
            let is_known = g.constant(is_less) == Some(1) || matches!(self.answer(g, is_less, g.input(head, ENTRY)), Some((true, _)));
            if !is_known { checks.push((before, init, limit)); }
        }
        for (test, x, y) in checks {
            let Some(predicate) = predicate else { return false };
            let control = g.input(predicate, 0);
            if !self.is_known_at(g, x, control) || !self.is_known_at(g, y, control) { return false; }
            let condition = compare(g, Op::Cmp(Kind::Int), test, x, y);
            self.insert_check(g, predicate, condition);
        }

        // Without polls (IdealLoopTree::remove_safepoints), as with HotSpot's serial collector.
        for i in 0..self.order.len() {
            let n = self.order[i];
            if g.op(n) == Op::SafePoint && self.innermost[i] == Some(index) { remove_poll(g, n); }
        }
        // The new test.
        let limit = if correction == 0 { limit } else {
            let by = g.int(if up { correction } else { -correction } as i32);
            g.math(Op::Add(Kind::Int), Kind::Int, &[limit, by])
        };
        let condition = compare(g, Op::Cmp(Kind::Int), if up { Test::Lt } else { Test::Gt }, next, limit);
        let (probability, count) = match g.node(branch).extra { Extra::Branch { probability, count } => (if stays { probability } else { 1.0 - probability }, count), _ => (0.5, -1.0) };
        let (yes, no) = add_branch(g, g.input(branch, 0), condition, probability, count);
        for (which, new) in [(stays, yes), (!stays, no)] {
            let old = g.projection_of_branch(branch, which).expect("both ways of a branch");
            for user in g.outs(old).to_vec() {
                for i in 0..g.node(user).ins.len() { if g.input(user, i) == old { rewire(g, user, i, new); } }
            }
            self.behind.insert(new, self.behind.get(&old).copied().unwrap_or(old));
        }
        let unswitched = if let Extra::Unswitched(count) = g.node(head).extra { count } else { 0 };
        g.nodes[head.idx()].extra = Extra::Counted(CountedLoop { unswitched, ..CountedLoop::new(Part::Normal, 1) });
        g.enqueue(phi);
        self.early.clear();
        true
    }

    /// loop_predication_impl: checks that are done in each iteration before anything can leave the
    /// loop, and that have the same result each time, or are of an index that counts, are done before
    /// the loop.
    fn predicate(&mut self, g: &mut Graph, index: usize) -> bool {
        let head = self.loops[index].head;
        let [Some(predicate), _] = self.parse_predicates(g, head) else { return false };
        // Those on the way to the jump back, the first one first.
        let (mut ways, mut at) = (vec![], self.place(g.input(head, BACK)));
        while at != usize::MAX && self.order[at] != head {
            if self.innermost[at] == Some(index) && matches!(g.op(self.order[at]), Op::IfProj(_)) { ways.push(self.order[at]); }
            at = self.idom[at];
        }
        let mut changed = false;
        while let Some(way) = ways.pop() {
            let Op::IfProj(which) = g.op(way) else { continue };
            let branch = g.input(way, 0);
            let Some(other) = g.projection_of_branch(branch, !which) else { continue };
            let Some((_, _, reason)) = trap_behind(g, other) else {
                if self.place(other) != usize::MAX && self.is_in_loop(other, index) { continue; }
                break;
            };
            if matches!(reason, TrapReason::Predicate | TrapReason::LoopLimit) { break; }
            let condition = g.input(branch, 1);
            if g.ty(condition).is_constant() { continue; }
            let control = g.input(predicate, 0);
            let new = if self.is_known_at(g, condition, control) {
                let condition = if which { condition } else { negated(g, condition) };
                self.insert_check(g, predicate, condition)
            } else {
                let Some(conditions) = self.range_predicates(g, index, condition, which, control) else { continue };
                conditions.into_iter().map(|c| self.insert_check(g, predicate, c)).last().expect("two checks")
            };
            self.answer_test(g, branch, which, new);
            changed = true;
        }
        changed
    }

    /// is_range_check_if and rc_predicate: that the first and the last index are in the bounds.
    /// They are computed as longs, so that nothing overflows.
    fn range_predicates(&mut self, g: &mut Graph, index: usize, condition: NodeId, which: bool, control: NodeId) -> Option<[NodeId; 2]> {
        let counter = counter(g, self.loops[index].head)?;
        let Op::Bool(test) = g.op(condition) else { return None };
        let cmp = g.input(condition, 1);
        if g.op(cmp) != Op::CmpU(Kind::Int) || test != if which { Test::Lt } else { Test::Ge } { return None; }
        let (at, length) = (g.input(cmp, 1), g.input(cmp, 2));
        let scaled = scaled_plus_offset(g, at, counter.phi)?;
        for n in [length, counter.init, counter.limit].into_iter().chain(scaled.offset) { if !self.is_known_at(g, n, control) { return None; } }
        if g.ty(length).as_range()?.lo < 0 { return None; }

        let long = Kind::Long;
        let widen = |g: &mut Graph, v: NodeId| g.math(Op::Convert(Kind::Int, long), long, &[v]);
        let (init, length, last) = (widen(g, counter.init), widen(g, length), last_number(g, &counter));

        let (scale, constant) = (g.integer(long, scaled.scale), g.integer(long, scaled.constant));
        let offset = scaled.offset.map(|o| widen(g, o));
        Some([init, last].map(|v| {
            let mut at = g.math(Op::Mul(long), long, &[v, scale]);
            for v in offset.into_iter().chain([constant]) { at = g.math(Op::Add(long), long, &[at, v]); }
            compare(g, Op::CmpU(long), Test::Lt, at, length)
        }))
    }
}

/// How a loop counts that `make_counted` has made.
pub(super) fn counter(g: &Graph, head: NodeId) -> Option<Counter> {
    if !matches!(g.node(head).extra, Extra::Counted(_)) || g.op(head) != Op::Loop || g.node(head).ins.len() != 3 { return None; }
    let back = g.input(head, BACK);
    if g.op(back) != Op::IfProj(true) { return None; }
    let condition = g.input(g.input(back, 0), 1);
    let up = match g.op(condition) { Op::Bool(Test::Lt) => true, Op::Bool(Test::Gt) => false, _ => return None };
    let cmp = g.input(condition, 1);
    let next = g.input(cmp, 1);
    if g.op(cmp) != Op::Cmp(Kind::Int) || g.op(next) != Op::Add(Kind::Int) { return None; }
    let (phi, stride) = (g.input(next, 1), g.constant(g.input(next, 2))?);
    if (stride > 0) != up || g.op(phi) != Op::Phi || g.input(phi, 0) != head || g.input(phi, BACK) != next { return None; }
    Some(Counter { phi, init: g.input(phi, ENTRY), stride, limit: g.input(cmp, 2) })
}

/// exact_limit, less the stride: the number in the last iteration as a long, if the limit allows the
/// first one.
fn last_number(g: &mut Graph, c: &Counter) -> NodeId {
    let long = Kind::Long;
    let [init, limit] = [c.init, c.limit].map(|v| g.math(Op::Convert(Kind::Int, long), long, &[v]));
    let (from, to) = if c.stride > 0 { (init, limit) } else { (limit, init) };
    let (one, by, stride) = (g.integer(long, 1), g.integer(long, c.stride.abs()), g.integer(long, c.stride));
    let distance = g.math(Op::Sub(long), long, &[to, from]);
    let distance = g.math(Op::Sub(long), long, &[distance, one]);
    let trips = if c.stride.abs() == 1 { distance } else { g.make(Op::Div(long), &[NONE, distance, by], Type::any(long)) };
    let distance = g.math(Op::Mul(long), long, &[trips, stride]);
    g.math(Op::Add(long), long, &[init, distance])
}

/// PhaseIdealLoop::replace_parallel_iv: a value that grows by a multiple of what the loop counts by
/// is computed from that.
pub(super) fn replace_parallel_counters(g: &mut Graph, c: &Counter) -> bool {
    let mut changed = false;
    for phi in phis_of(g, g.input(c.phi, 0)) {
        let next = g.input(phi, BACK);
        let Op::Add(num) = g.op(next) else { continue };
        if phi == c.phi || !num.is_integer() || g.input(next, 1) != phi { continue; }
        let Some(by) = g.constant(g.input(next, 2)) else { continue };
        if by == num.min() && c.stride == -1 || by % c.stride != 0 { continue; }
        let widen = |g: &mut Graph, v: NodeId| if num == Kind::Int { v } else { g.math(Op::Convert(Kind::Int, num), num, &[v]) };
        let (init, counted, ratio) = (widen(g, c.init), widen(g, c.phi), g.integer(num, by / c.stride));
        let before = g.math(Op::Mul(num), num, &[init, ratio]);
        let difference = g.math(Op::Sub(num), num, &[g.input(phi, ENTRY), before]);
        let scaled = g.math(Op::Mul(num), num, &[counted, ratio]);
        let value = g.math(Op::Add(num), num, &[scaled, difference]);
        g.replace(phi, value);
        changed = true;
    }
    changed
}

/// IdealLoopTree::do_remove_empty_loop, for one that has an iteration that its limit allows: it
/// has only its last one.
pub(super) fn remove_empty(g: &mut Graph, c: &Counter) {
    let head = g.input(c.phi, 0);
    let last = last_number(g, c);
    let last = g.math(Op::Convert(Kind::Long, Kind::Int), Kind::Int, &[last]);
    let ty = g.ty(c.phi);
    let last = g.make(Op::Cast(Kind::Int), &[g.input(head, ENTRY), last], ty);
    let (end, no) = (g.input(g.input(head, BACK), 0), g.int(0));
    rewire(g, end, 1, no);
    g.replace(c.phi, last);
}

/// PhiNode::Value for the number that such a loop counts.
pub(super) fn counted_range(g: &Graph, phi: NodeId) -> Option<Type> {
    let c = counter(g, g.input(phi, 0)).filter(|c| c.phi == phi)?;
    let (init, limit) = (g.ty(c.init).as_range()?, g.ty(c.limit).as_range()?);
    let steps = |distance: i64| if init.constant().is_some() && limit.constant().is_some() { distance / c.stride.abs() * c.stride.abs() } else { distance };
    Some(if c.stride > 0 {
        let last = if limit.hi - 1 > init.hi { init.hi + steps(limit.hi - 1 - init.hi) } else { init.hi };
        Type::range(Kind::Int, init.lo, last, 3)
    } else {
        let last = if limit.lo + 1 < init.lo { init.lo - steps(init.lo - limit.lo - 1) } else { init.lo };
        Type::range(Kind::Int, last, init.hi, 3)
    })
}

/// `scale * i + offset + constant`
struct Scaled { scale: i64, offset: Option<NodeId>, constant: i64 }

/// PhaseIdealLoop::is_scaled_iv_plus_offset
fn scaled_plus_offset(g: &Graph, n: NodeId, phi: NodeId) -> Option<Scaled> {
    if let Some(scale) = scaled(g, n, phi) { return Some(Scaled { scale, offset: None, constant: 0 }); }
    if g.op(n) != Op::Add(Kind::Int) {
        // x - y, of which one is scaled.
        if g.op(n) != Op::Sub(Kind::Int) { return None; }
        return scaled(g, g.input(n, 2), phi).map(|scale| Scaled { scale: -scale, offset: Some(g.input(n, 1)), constant: 0 });
    }
    let (x, y) = (g.input(n, 1), g.input(n, 2));
    if let Some(c) = g.constant(y) {
        let inner = scaled_plus_offset(g, x, phi)?;
        return Some(Scaled { constant: inner.constant + c, ..inner });
    }
    for (x, y) in [(x, y), (y, x)] {
        if let Some(inner) = scaled_plus_offset(g, x, phi).filter(|s| s.offset.is_none()) { return Some(Scaled { offset: Some(y), ..inner }); }
    }
    None
}
/// is_scaled_iv
fn scaled(g: &Graph, n: NodeId, phi: NodeId) -> Option<i64> {
    if n == phi { return Some(1); }
    if g.input(n, 1) != phi { return None; }
    let c = g.constant(g.input(n, 2))?;
    match g.op(n) { Op::Mul(Kind::Int) => Some(c), Op::Shl(Kind::Int) => Some(((1i32) << (c & 31)) as i64), _ => None }
}
