//! Registers for live ranges by coloring a graph (share/opto/chaitin.cpp, coalesce.cpp,
//! ifg.cpp, live.cpp, reg_split.cpp).

use super::machine::*;
use super::types::{Kind, Type};
use crate::compiler::bit_set::{BitSet, BitSets, Bits};
use crate::compiler::Bailout;
use fxhash::FxHashMap as HashMap;

/// By live range: its register, as `RegMask` numbers them.
pub(super) type Registers = Vec<Option<u8>>;

/// How narrowly a live range was split already.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Extent { Whole, Loop, Block, Use }

/// LRG
#[derive(Clone)]
struct Range {
    mask: RegMask,
    /// Of loads and stores, if it is spilled.
    cost: f64,
    /// Those that are alive together with it.
    neighbors: Vec<V>,
    extent: Extent,
    /// Its home in the frame, which always has its value.
    slot: Option<u32>,
}

struct Allocator<'a> {
    code: &'a mut MachineCode,
    /// By live range, over all rounds.
    extents: Vec<(Extent, Option<u32>)>,
    /// All its values are this constant, so that it needn't be stored.
    constants: Vec<Option<Type>>,
}

/// PhaseChaitin::Register_Allocate
pub(super) fn allocate_registers(code: &mut MachineCode) -> Result<Registers, Bailout> {
    leave_ssa(code);
    satisfy_instructions(code);
    let mut a = Allocator { extents: vec![(Extent::Whole, None); code.classes.len()], constants: vec![], code };
    // Each round splits something further, so it ends. HotSpot gives up at a number of rounds, too.
    for _ in 0..40 {
        a.extents.resize(a.code.classes.len(), (Extent::Whole, None));
        a.find_constants();
        let mut live_out = a.live_out();
        let mut ranges = a.build_graph(&live_out);
        let names = a.coalesce(&mut ranges);
        if names.iter().enumerate().any(|(v, name)| name.idx() != v) {
            a.rename(&names);
            // Copies that went away free registers.
            live_out = a.live_out();
            ranges = a.build_graph(&live_out);
        }
        let (registers, spilled) = a.color(&mut ranges);
        if spilled.is_empty() {
            // While each value still has what sets it: without that it would seem to be there from
            // the start of the method.
            find_oop_maps(a.code);
            a.remove_copies(&registers);
            return Ok(registers);
        }
        a.split(&spilled, &live_out)?;
        if cfg!(debug_assertions) { verify(a.code); }
    }
    Err("no registers after so many splits")
}

/// Copies instead of phis (PhaseAggressiveCoalesce::insert_copies). The value goes through
/// one of its own, so that phis of a block can exchange theirs.
fn leave_ssa(code: &mut MachineCode) {
    for b in 0..code.blocks.len() {
        let phis = code.blocks[b].code.iter().take_while(|m| m.inst == Inst::Phi).count();
        let phis: Vec<_> = code.blocks[b].code.drain(..phis).collect();
        let mut heads = vec![];
        for phi in phis {
            let to = phi.def.and_then(|d| d.value()).expect("the value of a phi");
            let class = code.class(to);
            let between = Operand::Value(code.new_value(class));
            for (i, &from) in phi.uses.iter().enumerate() {
                let pred = code.blocks[b].preds[i];
                let at = code.blocks[pred].code.len() - 1;
                code.blocks[pred].code.insert(at, Machine::copy(class.kind(), between, from));
            }
            heads.push(Machine::copy(class.kind(), Operand::Value(to), between));
        }
        code.blocks[b].code.splice(0..0, heads);
    }
}

/// Copies for what has to be in a certain register, or in that of another operand.
fn satisfy_instructions(code: &mut MachineCode) {
    let live_out = liveness(code);
    for b in 0..code.blocks.len() {
        let mut dies = last_uses(code, b, &live_out[b]);
        let mut out = vec![];
        let mut heads = 0;
        for (i, mut m) in std::mem::take(&mut code.blocks[b].code).into_iter().enumerate() {
            let class_of = |code: &MachineCode, o: Operand| code.class(o.value().expect("a value in a register"));
            if m.inst.is_two_address() && m.inst.commutes() {
                // Take the place of the one that isn't needed any more.
                if let [Operand::Value(x), Operand::Value(y)] = m.uses[..] {
                    if !dies[i].contains(&x) && dies[i].contains(&y) { m.uses.swap(0, 1); }
                }
            }
            for u in 0..m.operands {
                let class = class_of(code, m.uses[u]);
                if m.fixed_use(u, class).is_none() { continue; }
                let fixed = Operand::Value(code.new_value(class));
                out.push(Machine::copy(class.kind(), fixed, m.uses[u]));
                m.uses[u] = fixed;
            }
            if let (true, Some(to)) = (m.inst.is_two_address(), m.def) {
                let class = class_of(code, to);
                out.push(Machine::copy(class.kind(), to, m.uses[0]));
                m.uses[0] = to;
            }
            match (m.inst.fixed_def(), m.def) {
                (Some(_), Some(to)) => {
                    let class = class_of(code, to);
                    let fixed = Operand::Value(code.new_value(class));
                    m.def = Some(fixed);
                    let copy = Machine::copy(class.kind(), to, fixed);
                    if let Inst::Param(..) = m.inst {
                        // All of them are there at the start.
                        out.insert(heads, m);
                        heads += 1;
                    } else {
                        out.push(m);
                    }
                    out.push(copy);
                }
                _ => out.push(m),
            }
            dies[i].clear();
        }
        code.blocks[b].code = out;
    }
}

fn uses_of(m: &Machine) -> impl Iterator<Item = V> + '_ { m.uses.iter().filter_map(|u| u.value()) }
fn def_of(m: &Machine) -> Option<V> { m.def.and_then(|d| d.value()) }

/// PhaseLive: the values that are needed behind each block.
fn liveness(code: &MachineCode) -> BitSets {
    live_out(code, code.classes.len(), |o| o.value().map(|v| v.idx()))
}
/// PhaseLive::compute, of whatever `place` finds in the operands.
fn live_out(code: &MachineCode, size: usize, place: impl Fn(Operand) -> Option<usize>) -> BitSets {
    let n = code.blocks.len();
    // What a block sets, and what it needs from before. That is live on the way in, at least.
    let (mut sets, mut live_in) = (BitSets::new(n, size), BitSets::new(n, size));
    for (b, block) in code.blocks.iter().enumerate() {
        for m in block.code.iter().rev() {
            if let Some(d) = m.def.and_then(&place) { sets[b].insert(d); live_in[b].remove(d); }
            for u in m.uses.iter().filter_map(|&u| place(u)) { live_in[b].insert(u); }
        }
    }
    let (mut live_out, mut through) = (BitSets::new(n, size), BitSet::new(size));
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for b in (0..n).rev() {
            let mut is_new = false;
            for &s in &code.blocks[b].succs { is_new |= live_out[b].union(&live_in[s]); }
            if !is_new { continue; }
            through.assign(&live_out[b]);
            through.subtract(&sets[b]);
            changed |= live_in[b].union(&through);
        }
    }
    live_out
}

/// The upper halves of the registers are cleared where no vector is needed any more: behind
/// the loops with vectors, and before calls (vzeroupper of x86_64.ad's call and epilogue).
pub(super) fn leave_vectors(code: &mut MachineCode) {
    let touches: Vec<bool> = code.blocks.iter().map(|b| b.code.iter().any(|m| m.inst.has_vectors())).collect();
    if !touches.contains(&true) { return; }
    let live_out = liveness(code);
    let has_vector = |code: &MachineCode, live: &Bits| live.iter().any(|v| code.classes[v] == Class::Vector);
    let n = code.blocks.len();
    let mut in_loop = vec![false; n];
    for (b, &touched) in touches.iter().enumerate() { if let (true, Some(header)) = (touched, code.blocks[b].innermost_loop) { in_loop[header] = true; } }
    let is_busy: Vec<bool> = (0..n).map(|b| code.blocks[b].innermost_loop.is_some_and(|h| in_loop[h])).collect();
    let needs_after: Vec<bool> = (0..n).map(|b| has_vector(code, &live_out[b])).collect();
    // What is live where a block starts.
    let needs_before: Vec<bool> = (0..n).map(|b| {
        let mut live = live_out[b].to_set();
        for m in code.blocks[b].code.iter().rev() {
            if let Some(d) = def_of(m) { live.remove(d.idx()); }
            for u in uses_of(m) { live.insert(u.idx()); }
        }
        has_vector(code, &live)
    }).collect();
    // Within the loops with vectors nothing is cleared.
    let mut is_left_dirty = vec![false; n];
    let is_entered_dirty = |code: &MachineCode, is_left_dirty: &[bool], b: usize| code.blocks[b].preds.iter().any(|&p| is_left_dirty[p]);
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for b in 0..n {
            let is_dirty = (touches[b] || is_entered_dirty(code, &is_left_dirty, b)) && (is_busy[b] || needs_after[b]);
            if is_dirty && !is_left_dirty[b] { is_left_dirty[b] = true; changed = true; }
        }
    }
    let clear = || Machine::new(Inst::ZeroUpper, None, Uses::new());
    for b in 0..n {
        let mut is_dirty = is_entered_dirty(code, &is_left_dirty, b);
        let mut out = vec![];
        if is_dirty && !is_busy[b] && !needs_before[b] { out.push(clear()); is_dirty = false; }
        for m in std::mem::take(&mut code.blocks[b].code) {
            let is_end = m.inst.is_end() && (!is_busy[b] && !needs_after[b]) || matches!(m.inst, Inst::Return | Inst::Trap(_));
            if m.inst.has_vectors() { is_dirty = true; }
            // Behind a call, nothing comes before the end of its block.
            else if is_dirty && (m.inst.kills_vectors() || is_end && !matches!(m.inst, Inst::Catch { .. })) { out.push(clear()); is_dirty = false; }
            out.push(m);
        }
        code.blocks[b].code = out;
    }
}

/// PhaseChaitin::verify: nothing is needed that no way from the start has set, neither a value
/// nor a slot.
fn verify(code: &MachineCode) {
    let n = code.classes.len();
    let place = |o: &Operand| match *o {
        Operand::Value(v) => Some(v.idx()),
        // What a state has as a constant has no place.
        Operand::Slot(u32::MAX) => None,
        Operand::Slot(slot) => Some(n + slot as usize),
    };
    let mut live_in = BitSets::new(code.blocks.len(), n + code.slots.len());
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for b in (0..code.blocks.len()).rev() {
            let mut live = BitSet::new(n + code.slots.len());
            for &s in &code.blocks[b].succs { live.union(&live_in[s]); }
            for m in code.blocks[b].code.iter().rev() {
                if let Some(d) = m.def.as_ref().and_then(place) { live.remove(d); }
                for u in m.uses.iter().filter_map(place) { live.insert(u); }
            }
            changed |= live_in[b].union(&live);
        }
    }
    if let Some(x) = (0..n + code.slots.len()).find(|&x| live_in[0].contains(x)) {
        panic!("{} is used without a value", if x < n { format!("value {x}") } else { format!("slot {}", x - n) });
    }
}

/// By instruction of a block: the values that nothing behind it needs.
fn last_uses(code: &MachineCode, b: usize, live_out: &Bits) -> Vec<Vec<V>> {
    let mut live = live_out.to_set();
    let mut dies = vec![vec![]; code.blocks[b].code.len()];
    for (i, m) in code.blocks[b].code.iter().enumerate().rev() {
        if let Some(d) = def_of(m) { live.remove(d.idx()); }
        for u in uses_of(m) { if !live.contains(u.idx()) { live.insert(u.idx()); dies[i].push(u); } }
    }
    dies
}

/// OopFlow and ComputeRelativeLiveness of buildOopMap.cpp: where references are that something
/// behind each call needs, or its state.
fn find_oop_maps(code: &mut MachineCode) {
    let values = code.classes.len();
    let place = |o: Operand| match o { Operand::Value(v) => Some(v.idx()), Operand::Slot(u32::MAX) => None, Operand::Slot(s) => Some(values + s as usize) };
    let is_reference = |code: &MachineCode, i: usize| if i < values { code.classes[i] == Class::Ref } else { code.slots[i - values] == Class::Ref };
    let size = values + code.slots.len();
    let step = |live: &mut BitSet, m: &Machine| {
        if let Some(d) = m.def.and_then(place) { live.remove(d); }
        for u in m.uses.iter().filter_map(|&u| place(u)) { live.insert(u); }
    };
    let live_out = live_out(code, size, place);
    for b in 0..code.blocks.len() {
        let mut live = live_out[b].to_set();
        for i in (0..code.blocks[b].code.len()).rev() {
            let m = &code.blocks[b].code[i];
            if m.has_debug_info() {
                let mut behind = live.clone();
                if let Some(d) = m.def.and_then(place) { behind.remove(d); }
                for u in m.uses[m.operands..].iter().filter_map(|&u| place(u)) { behind.insert(u); }
                let oops = behind.iter().filter(|&i| is_reference(code, i))
                    .map(|i| if i < values { Operand::Value(V(i as u32)) } else { Operand::Slot((i - values) as u32) }).collect();
                code.blocks[b].code[i].oops = oops;
            }
            step(&mut live, &code.blocks[b].code[i]);
        }
    }
}

impl Allocator<'_> {
    fn live_out(&self) -> BitSets { liveness(self.code) }

    fn find_constants(&mut self) {
        let mut defs: Vec<Vec<Inst>> = vec![vec![]; self.code.classes.len()];
        for m in self.code.blocks.iter().flat_map(|b| &b.code) { if let Some(d) = def_of(m) { defs[d.idx()].push(m.inst); } }
        self.constants = defs.into_iter().map(|d| match d[..] { [Inst::Con(ty)] if ty.constant_bits().is_some() => Some(ty), _ => None }).collect();
    }

    /// build_ifg_physical, and the masks and costs of gather_lrg_masks.
    fn build_graph(&self, live_out: &BitSets) -> Vec<Range> {
        let code = &*self.code;
        let mut ranges: Vec<Range> = code.classes.iter().zip(&self.extents)
            .map(|(c, &(extent, slot))| Range { mask: c.mask(), cost: 0.0, neighbors: vec![], extent, slot }).collect();
        for (b, block) in code.blocks.iter().enumerate() {
            let mut live = live_out[b].to_set();
            for m in block.code.iter().rev() {
                if let Some(d) = def_of(m) {
                    if let Some(fixed) = m.inst.fixed_def() { ranges[d.idx()].mask = ranges[d.idx()].mask.and(fixed); }
                    live.remove(d.idx());
                    // The source of a copy has the same value.
                    let source = matches!(m.inst, Inst::Copy(_)).then(|| m.uses[0].value()).flatten();
                    for other in live.iter().map(|i| V(i as u32)).filter(|&o| Some(o) != source && code.class(o).has_registers_of(code.class(d))) {
                        ranges[d.idx()].neighbors.push(other);
                        ranges[other.idx()].neighbors.push(d);
                    }
                    ranges[d.idx()].cost += block.frequency;
                }
                let kills = m.inst.kills();
                if m.inst.kills_vectors() { for v in live.iter().filter(|&v| code.classes[v] == Class::Vector) { ranges[v].mask = RegMask::NONE; } }
                if !kills.is_empty() { for v in live.iter() { ranges[v].mask = ranges[v].mask.without(kills); } }
                for (i, u) in m.uses.iter().enumerate() {
                    let Some(v) = u.value() else { continue };
                    live.insert(v.idx());
                    let range = &mut ranges[v.idx()];
                    // The values of the state are read when the registers may be overwritten.
                    if i >= m.operands { range.mask = range.mask.without(m.inst.kills()); continue; }
                    range.cost += block.frequency;
                    match m.fixed_use(i, code.class(v)) {
                        Some(fixed) => range.mask = range.mask.and(fixed),
                        None => range.mask = range.mask.without(m.inst.not_for_uses()),
                    }
                }
                // They are read after registers were overwritten: both have to be somewhere else.
                if !m.inst.not_for_uses().is_empty() && m.operands == 2 {
                    if let (Some(x), Some(y)) = (m.uses[0].value(), m.uses[1].value().filter(|&y| m.uses[0] != Operand::Value(y))) {
                        ranges[x.idx()].neighbors.push(y);
                        ranges[y.idx()].neighbors.push(x);
                    }
                }
            }
        }
        for r in &mut ranges { r.neighbors.sort_unstable(); r.neighbors.dedup(); }
        ranges
    }

    /// PhaseConservativeCoalesce: the ends of a copy become one live range, if that can be
    /// colored when they can. What each is called then.
    fn coalesce(&self, ranges: &mut [Range]) -> Vec<V> {
        let mut names: Vec<V> = (0..ranges.len() as u32).map(V).collect();
        fn name(names: &mut [V], v: V) -> V {
            let mut v = v;
            while names[v.idx()] != v { names[v.idx()] = names[names[v.idx()].idx()]; v = names[v.idx()]; }
            v
        }
        let mut copies: Vec<(f64, V, V)> = self.code.blocks.iter().flat_map(|b| b.code.iter().filter_map(|m| match (m.inst, def_of(m)) {
            (Inst::Copy(_), Some(d)) => m.uses[0].value().map(|s| (b.frequency, d, s)),
            _ => None,
        })).collect();
        copies.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for &(_, d, s) in &copies {
                let (a, b) = (name(&mut names, d), name(&mut names, s));
                if a == b || self.code.class(a) != self.code.class(b) || ranges[a.idx()].neighbors.binary_search(&b).is_ok() { continue; }
                // What was split stays apart, or it would be spilled again.
                if ranges[a.idx()].extent != ranges[b.idx()].extent || ranges[a.idx()].slot != ranges[b.idx()].slot { continue; }
                let mask = ranges[a.idx()].mask.and(ranges[b.idx()].mask);
                if mask.is_empty() { continue; }
                // Briggs: fewer neighbors that may keep it from getting a register than it has registers.
                let mut all = ranges[a.idx()].neighbors.clone();
                all.extend(&ranges[b.idx()].neighbors);
                all.sort_unstable();
                all.dedup();
                let is_significant = |v: &V| {
                    let (n, near_both) = (&ranges[v.idx()], ranges[a.idx()].neighbors.binary_search(v).is_ok() && ranges[b.idx()].neighbors.binary_search(v).is_ok());
                    !n.mask.and(mask).is_empty() && n.neighbors.len() - near_both as usize >= n.mask.len() as usize
                };
                if all.iter().filter(|v| is_significant(v)).count() >= mask.len() as usize { continue; }
                for v in &ranges[b.idx()].neighbors.clone() {
                    let near = &mut ranges[v.idx()].neighbors;
                    let at = near.binary_search(&b).expect("neighbors know each other");
                    near.remove(at);
                    if let Err(at) = near.binary_search(&a) { near.insert(at, a); }
                }
                let cost = ranges[b.idx()].cost;
                ranges[b.idx()].neighbors.clear();
                let range = &mut ranges[a.idx()];
                (range.neighbors, range.mask) = (all, mask);
                range.cost += cost;
                names[b.idx()] = a;
                changed = true;
            }
        }
        (0..names.len() as u32).map(|v| name(&mut names, V(v))).collect()
    }

    fn rename(&mut self, names: &[V]) {
        for block in &mut self.code.blocks {
            for m in &mut block.code {
                for o in m.uses.iter_mut().chain(&mut m.def) { if let Operand::Value(v) = o { *v = names[v.idx()]; } }
            }
            block.code.retain(|m| !(matches!(m.inst, Inst::Copy(_)) && m.def == Some(m.uses[0])));
        }
        // A live range that has several values now isn't a constant.
        self.find_constants();
    }

    /// Simplify and Select: a register for each live range, and those for which there was none.
    fn color(&self, ranges: &mut [Range]) -> (Registers, Vec<V>) {
        let n = ranges.len();
        let mut is_used = vec![false; n];
        let mut partners: Vec<Vec<V>> = vec![vec![]; n];
        for m in self.code.blocks.iter().flat_map(|b| &b.code) {
            for v in uses_of(m).chain(def_of(m)) { is_used[v.idx()] = true; }
            // A copy that stayed, or an operand whose register the result would like.
            let likes = matches!(m.inst, Inst::Copy(_) | Inst::Add { .. } | Inst::AddImm { .. });
            if let (true, Some(d)) = (likes, def_of(m)) {
                for s in uses_of(m).filter(|&s| self.code.class(s).has_registers_of(self.code.class(d))) { partners[d.idx()].push(s); partners[s.idx()].push(d); }
            }
        }
        let mut spilled: Vec<V> = (0..n).filter(|&v| is_used[v] && ranges[v].mask.is_empty()).map(|v| V(v as u32)).collect();
        let mut degree: Vec<usize> = ranges.iter().map(|r| r.neighbors.len()).collect();
        let mut is_there: Vec<bool> = (0..n).map(|v| is_used[v] && !ranges[v].mask.is_empty()).collect();
        for v in 0..n { if !is_there[v] { for o in ranges[v].neighbors.clone() { degree[o.idx()] -= 1; } } }
        let mut left = is_there.iter().filter(|t| **t).count();
        let mut low: Vec<usize> = (0..n).filter(|&v| is_there[v] && degree[v] < ranges[v].mask.len() as usize).collect();
        let mut stack = vec![];
        while left > 0 {
            let v = match low.pop() {
                Some(v) if !is_there[v] => continue,
                Some(v) => v,
                // The one that is cheapest to do without, for what it frees.
                None => {
                    let score = |v: usize| if ranges[v].extent == Extent::Use { f64::INFINITY } else { ranges[v].cost / degree[v] as f64 };
                    (0..n).filter(|&v| is_there[v]).min_by(|&a, &b| score(a).total_cmp(&score(b))).expect("a live range is left")
                }
            };
            is_there[v] = false;
            left -= 1;
            stack.push(v);
            for o in &ranges[v].neighbors {
                let o = o.idx();
                degree[o] -= 1;
                if is_there[o] && degree[o] + 1 == ranges[o].mask.len() as usize { low.push(o); }
            }
        }
        let mut registers: Registers = vec![None; n];
        while let Some(v) = stack.pop() {
            let mut free = ranges[v].mask;
            for o in &ranges[v].neighbors { if let Some(r) = registers[o.idx()] { free = free.without(RegMask(1 << r)); } }
            // bias_color: that of the other end of a copy, or one that it can have, too.
            let wanted = partners[v].iter().filter_map(|p| registers[p.idx()]).find(|&r| free.has(r));
            let shared = || partners[v].iter().filter(|p| registers[p.idx()].is_none()).map(|p| ranges[p.idx()].mask.and(free)).find(|m| !m.is_empty() && *m != free).and_then(RegMask::first);
            match wanted.or_else(shared).or_else(|| free.first()) {
                Some(r) => registers[v] = Some(r),
                None => spilled.push(V(v as u32)),
            }
        }
        (registers, spilled)
    }

    /// PhaseChaitin::Split: a spilled live range is in memory, and in registers for a while
    /// where it is used: in a whole loop without calls and up to the next call elsewhere, or
    /// else in a block, or else for one instruction.
    fn split(&mut self, spilled: &[V], live_out: &BitSets) -> Result<(), Bailout> {
        let code = &*self.code;
        let has_call: Vec<bool> = code.blocks.iter().map(|block| block.code.iter().any(|m| m.inst.kills() == RegMask::ALL)).collect();
        let mut loop_has_call = vec![false; code.blocks.len()];
        for b in (0..code.blocks.len()).filter(|&b| has_call[b]) { for h in code.loops_of(b) { loop_has_call[h] = true; } }
        // What a split puts into a block doesn't mention another one there.
        let mut blocks: HashMap<V, Vec<usize>> = spilled.iter().map(|&v| (v, vec![])).collect();
        for (b, block) in code.blocks.iter().enumerate() {
            for v in block.code.iter().flat_map(|m| uses_of(m).chain(def_of(m))) {
                if let Some(blocks) = blocks.get_mut(&v) { if blocks.last() != Some(&b) { blocks.push(b); } }
            }
        }
        for &v in spilled {
            let (extent, slot) = self.extents[v.idx()];
            if extent == Extent::Whole && self.constants[v.idx()].is_none() {
                if let Some(rare) = Rare::find(self.code, v, &blocks[&v], live_out, &has_call) {
                    self.split_rare(v, &blocks[&v], rare, live_out);
                    continue;
                }
            }
            let extent = match extent {
                Extent::Whole => Extent::Loop,
                Extent::Loop => Extent::Block,
                Extent::Block => Extent::Use,
                Extent::Use => return Err("no register for one instruction"),
            };
            let (home, is_new) = match (self.constants[v.idx()], slot) {
                (Some(ty), _) => (Home::Constant(ty), false),
                (None, Some(slot)) => (Home::Slot(slot), false),
                (None, None) => (Home::Slot(self.new_slot(v)), true),
            };
            Splitter { v, extent, home, is_new, in_loop: HashMap::default() }.split(self, &blocks[&v], live_out, &loop_has_call, &has_call);
        }
        Ok(())
    }

    fn new_slot(&mut self, v: V) -> u32 {
        let class = self.code.class(v);
        let slot = self.code.slots.len();
        self.code.slots.resize(slot + class.words(), class);
        slot as u32
    }

    /// Where calls are rare, they pay for the value alone: it is stored on the way there and loaded on
    /// the way back. Everywhere else it stays one live range, without calls.
    fn split_rare(&mut self, v: V, blocks: &[usize], rare: Rare, live_out: &BitSets) {
        let num = self.code.class(v).kind();
        let slot = self.new_slot(v);
        let there = self.code.new_value(self.code.class(v));
        self.extents.resize(self.code.classes.len(), (Extent::Block, Some(slot)));
        let blocks: Vec<usize> = blocks.iter().copied().filter(|&b| rare.is_in[b]).collect();
        for &b in &blocks {
            for m in &mut self.code.blocks[b].code {
                for o in m.uses.iter_mut().chain(&mut m.def) { if *o == Operand::Value(v) { *o = Operand::Value(there); } }
            }
        }
        // It has a register only within blocks there, whatever the loops.
        let calls = vec![true; self.code.blocks.len()];
        Splitter { v: there, extent: Extent::Block, home: Home::Slot(slot), is_new: true, in_loop: HashMap::default() }.split(self, &blocks, live_out, &calls, &calls);
        for b in rare.entries { self.code.blocks[b].code.insert(0, Machine::copy(num, Operand::Slot(slot), Operand::Value(v))); }
        for b in rare.exits {
            let at = self.code.blocks[b].code.len() - 1;
            self.code.blocks[b].code.insert(at, Machine::copy(num, Operand::Value(v), Operand::Slot(slot)));
        }
    }

    /// post_allocate_copy_removal: copies from a register to itself.
    fn remove_copies(&mut self, registers: &Registers) {
        for block in &mut self.code.blocks {
            block.code.retain(|m| {
                let (Inst::Copy(_), Some(Operand::Value(d)), Operand::Value(s)) = (m.inst, m.def, m.uses.first().copied().unwrap_or(Operand::Slot(0))) else { return true };
                registers[d.idx()] != registers[s.idx()]
            });
        }
    }
}

/// Blocks around calls that a value is needed behind, which run rarely compared with those that use it.
struct Rare {
    is_in: Vec<bool>,
    /// The first ones on the way there, and the last ones on the way back.
    entries: Vec<usize>,
    exits: Vec<usize>,
}

impl Rare {
    fn find(code: &MachineCode, v: V, blocks: &[usize], live_out: &BitSets, has_call: &[bool]) -> Option<Self> {
        /// How often they may run for each time that the most frequent use does.
        const MOST: f64 = 0.25;
        let n = code.blocks.len();
        let has = |operands: &[Operand]| operands.contains(&Operand::Value(v));
        let leaves: Vec<bool> = (0..n).map(|b| live_out[b].contains(v.idx())).collect();
        let mut enters = leaves.clone();
        for &b in blocks { if let Some(m) = code.blocks[b].code.iter().find(|m| has(&m.uses) || def_of(m) == Some(v)) { enters[b] = has(&m.uses); } }
        let crosses_call = |b: usize| {
            let mut is_live = leaves[b];
            has_call[b] && code.blocks[b].code.iter().rev().any(|m| {
                is_live &= def_of(m) != Some(v);
                let crosses = m.inst.kills() == RegMask::ALL && (is_live || has(&m.uses[m.operands..]));
                is_live |= has(&m.uses);
                crosses
            })
        };
        let frequency = |b: usize| code.blocks[b].frequency;
        let mentions = |b: usize| code.blocks[b].code.iter().map(|m| has(&m.uses[..m.operands]) as usize + (def_of(m) == Some(v)) as usize).sum::<usize>();
        let most = blocks.iter().filter(|&&b| mentions(b) > 0).map(|&b| frequency(b)).fold(0.0, f64::max) * MOST;

        let calls: Vec<usize> = (0..n).filter(|&b| crosses_call(b)).collect();
        if calls.is_empty() || calls.iter().any(|&b| frequency(b) > most) { return None; }
        let mut is_in = vec![false; n];
        let mut left = calls.clone();
        while let Some(b) = left.pop() {
            if std::mem::replace(&mut is_in[b], true) { continue; }
            let block = &code.blocks[b];
            left.extend(block.succs.iter().filter(|&&s| enters[s] && frequency(s) <= most));
            if enters[b] { left.extend(block.preds.iter().filter(|&&p| frequency(p) <= most)); }
        }
        // The ways in and back need a place for their copies.
        let is_entry = |is_in: &[bool], b: usize| is_in[b] && enters[b] && code.blocks[b].preds.iter().any(|&p| !is_in[p]);
        let is_exit = |is_in: &[bool], b: usize| is_in[b] && code.blocks[b].succs.iter().any(|&s| enters[s] && !is_in[s]);
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for b in 0..n {
                let is_mixed = is_entry(&is_in, b) && code.blocks[b].preds.iter().any(|&p| is_in[p]);
                let ends_with_call = is_exit(&is_in, b) && code.blocks[b].code.last().is_some_and(|m| m.inst.kills() == RegMask::ALL);
                if is_mixed || ends_with_call { is_in[b] = false; changed = true; }
            }
        }
        if calls.iter().any(|&b| !is_in[b]) { return None; }
        let entries: Vec<usize> = (0..n).filter(|&b| is_entry(&is_in, b)).collect();
        let exits: Vec<usize> = (0..n).filter(|&b| is_exit(&is_in, b)).collect();
        let copies: f64 = entries.iter().chain(&exits).map(|&b| frequency(b)).sum();
        let elsewhere: f64 = blocks.iter().filter(|&&b| !is_in[b]).map(|&b| frequency(b) * mentions(b) as f64).sum();
        (2.0 * copies < elsewhere).then_some(Rare { is_in, entries, exits })
    }
}

/// Where a spilled value always is.
#[derive(Copy, Clone)]
enum Home { Slot(u32), Constant(Type) }

struct Splitter {
    v: V,
    /// Of the live ranges that it becomes.
    extent: Extent,
    home: Home,
    /// It isn't stored there yet.
    is_new: bool,
    /// By loop header: the live range for all of the loop.
    in_loop: HashMap<usize, V>,
}

impl Splitter {
    fn fresh(&self, a: &mut Allocator, extent: Extent) -> V {
        let slot = match self.home { Home::Slot(s) => Some(s), Home::Constant(_) => None };
        a.extents.push((extent, slot));
        a.code.new_value(a.code.class(self.v))
    }
    fn load(&self, to: V, num: Kind) -> Machine {
        match self.home {
            Home::Constant(ty) => Machine::new(Inst::Con(ty), Some(to), Uses::new()),
            Home::Slot(slot) => Machine::copy(num, Operand::Value(to), Operand::Slot(slot)),
        }
    }
    fn mentions(&self, m: &Machine) -> bool { def_of(m) == Some(self.v) || uses_of(m).any(|u| u == self.v) }

    fn split(mut self, a: &mut Allocator, blocks: &[usize], live_out: &BitSets, loop_has_call: &[bool], has_call: &[bool]) {
        let num = a.code.class(self.v).kind();
        let loop_around = |code: &MachineCode, b: usize| code.loops_of(b).filter(|&h| !loop_has_call[h]).last();
        let webs = if self.extent == Extent::Loop && matches!(self.home, Home::Slot(_)) {
            let is_apart: Vec<_> = (0..a.code.blocks.len()).map(|b| loop_around(a.code, b).is_some()).collect();
            Webs::find(a.code, self.v, blocks, &is_apart, has_call)
        } else { Webs::default() };
        // The states of polls get it from its home.
        let reading: Vec<usize> = blocks.iter().filter(|&&b| a.code.blocks[b].code.iter().any(|m| self.reads(m))).filter_map(|&b| loop_around(a.code, b)).collect();
        let mut names = HashMap::default();
        for &b in blocks {
            let around = if self.extent == Extent::Loop { loop_around(a.code, b).filter(|h| reading.contains(h)) } else { None };
            let for_loop = around.map(|h| self.in_loop.get(&h).copied().unwrap_or_else(|| { let r = self.fresh(a, self.extent); self.in_loop.insert(h, r); r }));
            let [entry, exit] = [&webs.entry, &webs.exit].map(|w| w.get(&b).map(|&w| *names.entry(w).or_insert_with(|| self.fresh(a, self.extent))));
            self.split_block(a, b, for_loop, [entry, exit], num);
        }
        for (&header, &r) in &self.in_loop {
            // On the way in, if it has a value there.
            for p in a.code.blocks[header].preds.clone() {
                if a.code.loops_of(p).any(|h| h == header) || !live_out[p].contains(self.v.idx()) { continue; }
                let at = a.code.blocks[p].code.len() - 1;
                a.code.blocks[p].code.insert(at, self.load(r, num));
            }
        }
    }

    /// `entry` and `exit`: the live ranges that have it where the block starts and ends.
    fn split_block(&self, a: &mut Allocator, b: usize, for_loop: Option<V>, [entry, exit]: [Option<V>; 2], num: Kind) {
        let v = Operand::Value(self.v);
        let in_block = self.extent.max(Extent::Block);
        let mut out = vec![];
        // The live range that has it from here on.
        let mut current = for_loop.or(entry);
        let code = std::mem::take(&mut a.code.blocks[b].code);
        // Whether a register with it is of use after the ith instruction.
        let is_wanted = |i: usize| {
            let next = code[i + 1..].iter().find(|m| m.inst.kills() == RegMask::ALL || self.reads(m) || m.def == Some(v));
            self.extent != Extent::Use && next.map_or(exit.is_some(), |m| self.reads(m))
        };
        for i in 0..code.len() {
            let mut m = code[i].clone();
            if m.inst.kills() == RegMask::ALL { current = for_loop; }
            if !self.mentions(&m) { out.push(m); continue; }
            self.split_state(&mut m);
            let is_copy = matches!(m.inst, Inst::Copy(_));
            let is_def = m.def == Some(v);
            if is_def && (matches!(self.home, Home::Constant(_)) || matches!((self.home, m.uses.first()), (Home::Slot(s), Some(&Operand::Slot(from))) if is_copy && s == from)) {
                // Its home has this value. The register for the loop has it from here on, if not
                // from the way into the loop.
                if let Some(r) = for_loop { out.push(self.load(r, num)); }
                current = for_loop;
                continue;
            }
            let is_read = self.reads(&m);
            if is_read {
                if let (None, true, Some(Operand::Value(to)), false) = (current, is_copy, m.def, is_wanted(i)) {
                    // The copy itself is the load.
                    out.push(self.load(to, num));
                    continue;
                }
                let r = current.unwrap_or_else(|| { let r = self.fresh(a, in_block); out.push(self.load(r, num)); r });
                for u in &mut m.uses[..m.operands] { if *u == v { *u = Operand::Value(r); } }
                current = if self.extent == Extent::Use { None } else { Some(r) };
                if m.inst.kills() == RegMask::ALL { current = for_loop; }
            }
            if !is_def { out.push(m); continue; }

            // What comes next needs this register: a store to its home that is there already, or
            // the instruction for whose first operand this is a copy.
            let next = code[i + 1..].iter().find(|m| self.mentions(m));
            let is_changed_next = next.is_some_and(|n| n.def == Some(v) && n.inst.is_two_address());
            let is_stored_next = !self.is_new && next.is_some_and(|n| matches!((n.def, self.home), (Some(Operand::Slot(to)), Home::Slot(s)) if to == s));
            let Home::Slot(slot) = self.home else { unreachable!("a constant that is defined twice") };
            if self.is_new && is_copy && !is_changed_next && for_loop.is_none() && m.uses[0].value().is_some() && !is_wanted(i) {
                // The copy itself is the store.
                m.def = Some(Operand::Slot(slot));
                current = None;
                out.push(m);
                continue;
            }
            let r = match (for_loop, m.inst.is_two_address(), m.uses.first()) {
                (Some(r), _, _) | (None, true, Some(&Operand::Value(r))) => r,
                _ => self.fresh(a, in_block),
            };
            m.def = Some(Operand::Value(r));
            out.push(m);
            if self.is_new && !is_changed_next { out.push(Machine::copy(num, Operand::Slot(slot), Operand::Value(r))); }
            current = if self.extent == Extent::Use && !is_changed_next && !is_stored_next { None } else { Some(r) };
        }
        if let Some(exit) = exit {
            match current {
                Some(r) if r == exit => {}
                // One that is only of this block.
                Some(r) if Some(r) != entry => for m in &mut out {
                    for o in m.uses.iter_mut().chain(&mut m.def) { if *o == Operand::Value(r) { *o = Operand::Value(exit); } }
                },
                Some(r) => out.insert(out.len() - 1, Machine::copy(num, Operand::Value(exit), Operand::Value(r))),
                None => out.insert(out.len() - 1, self.load(exit, num)),
            }
        }
        a.code.blocks[b].code = out;
    }
    /// Not only in its state.
    fn reads(&self, m: &Machine) -> bool { m.uses[..m.operands].contains(&Operand::Value(self.v)) }

    /// The interpreter gets it from its home.
    fn split_state(&self, m: &mut Machine) {
        for u in m.operands..m.uses.len() {
            if m.uses[u] != Operand::Value(self.v) { continue; }
            match self.home {
                Home::Slot(slot) => m.uses[u] = Operand::Slot(slot),
                Home::Constant(ty) => {
                    let bits = ty.constant_bits().expect("a constant");
                    let values = m.state.iter_mut().flat_map(|s| s.locals.iter_mut().flatten().chain(&mut s.stack)).map(|(_, value)| value);
                    for value in values.chain(m.objects.iter_mut().flat_map(|o| &mut o.fields).map(|(_, _, value)| value)) { if *value == StateValue::Use(u) { *value = StateValue::Constant(bits); } }
                    // Nothing refers to it any more.
                    m.uses[u] = Operand::Slot(u32::MAX);
                }
            }
        }
    }
}

/// Where a value that is split stays in a register from one block to the next, as nothing on the
/// way overwrites all of them (what PhaseChaitin::Split knows as UPblock and Reachblock). By
/// block: a number for the live range that has it where the block starts, and where it ends.
#[derive(Default)]
struct Webs { entry: HashMap<usize, usize>, exit: HashMap<usize, usize> }

/// What has the value at the end of a block.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Holder { Nothing, New, /** What had it at the start. */ Entry }

impl Webs {
    /// `blocks`: those that mention it. `is_apart`: blocks in loops that have a live range of their own.
    fn find(code: &MachineCode, v: V, blocks: &[usize], is_apart: &[bool], has_call: &[bool]) -> Self {
        let n = code.blocks.len();
        // At the end, if a register has it at the start and if not, and whether one is of use at
        // the start: None if that depends on what comes behind.
        let mut ends: Vec<[Holder; 2]> = has_call.iter().map(|&call| if call { [Holder::Nothing; 2] } else { [Holder::Entry, Holder::Nothing] }).collect();
        let mut is_wanted: Vec<Option<bool>> = has_call.iter().map(|&call| call.then_some(false)).collect();
        for &b in blocks {
            ends[b] = [Holder::Entry, Holder::Nothing];
            is_wanted[b] = None;
            for m in &code.blocks[b].code {
                let is_read = m.uses[..m.operands].contains(&Operand::Value(v));
                let is_def = def_of(m) == Some(v);
                let is_call = m.inst.kills() == RegMask::ALL;
                if is_wanted[b].is_none() && (is_read || is_def || is_call) { is_wanted[b] = Some(is_read); }
                for end in &mut ends[b] {
                    if is_read && *end == Holder::Nothing { *end = Holder::New; }
                    if is_call { *end = Holder::Nothing; }
                    if is_def && !(is_read && m.inst.is_two_address()) { *end = Holder::New; }
                }
            }
        }

        let preds = |b: usize| code.blocks[b].preds.iter().copied();
        let mut is_there: Vec<bool> = (0..n).map(|b| !is_apart[b] && !code.blocks[b].preds.is_empty()).collect();
        let end = |is_there: &[bool], b: usize| if is_apart[b] { Holder::Nothing } else { ends[b][!is_there[b] as usize] };
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for b in 0..n { if is_there[b] && preds(b).any(|p| end(&is_there, p) == Holder::Nothing) { is_there[b] = false; changed = true; } }
        }
        let mut has_entry: Vec<bool> = (0..n).map(|b| is_there[b] && is_wanted[b] == Some(true)).collect();
        changed = true;
        while std::mem::take(&mut changed) {
            for b in (0..n).rev() {
                if !has_entry[b] && is_there[b] && is_wanted[b].is_none() && code.blocks[b].succs.iter().any(|&s| has_entry[s]) { has_entry[b] = true; changed = true; }
            }
        }

        // The starts, and behind them the ends.
        let mut webs: Vec<usize> = (0..2 * n).collect();
        fn root(webs: &mut [usize], mut i: usize) -> usize { while webs[i] != i { webs[i] = webs[webs[i]]; i = webs[i]; } i }
        let mut found = Webs::default();
        for b in (0..n).filter(|&b| has_entry[b]) {
            for p in preds(b) { let (x, y) = (root(&mut webs, b), root(&mut webs, n + p)); webs[x] = y; found.exit.insert(p, 0); }
        }
        for b in (0..n).filter(|&b| has_entry[b] && ends[b][0] == Holder::Entry && found.exit.contains_key(&b)) { let (x, y) = (root(&mut webs, b), root(&mut webs, n + b)); webs[x] = y; }
        for (&b, web) in &mut found.exit { *web = root(&mut webs, n + b); }
        found.entry = (0..n).filter(|&b| has_entry[b]).map(|b| (b, root(&mut webs, b))).collect();
        found
    }
}
