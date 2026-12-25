//! Where the values of a method are in WebAssembly: each has a local variable, which others
//! share when it is dead. The collector doesn't see those. So a reference that is alive during a
//! call also has a slot in the frame, and is read from there before its next use.

use crate::compiler::asm::wasm::ValType;
use crate::compiler::bit_set::BitSet;
use fxhash::FxHashMap as HashMap;

/// A method as its generator sees it. Blocks, values and instructions are numbers; an instruction has that
/// of its value. Constants aren't among the values that these functions give.
pub(crate) trait Method {
    /// The blocks in the order of the code.
    fn order(&self) -> &[usize];
    fn blocks(&self) -> usize;
    /// How many values and instructions there are.
    fn values(&self) -> usize;
    fn preds(&self, block: usize) -> Vec<usize>;
    fn succs(&self, block: usize) -> Vec<usize>;
    fn phis(&self, block: usize) -> Vec<usize>;
    /// Those that run, in order, without the phis and the end.
    fn instrs(&self, block: usize) -> Vec<usize>;
    fn operands(&self, instr: usize) -> Vec<usize>;
    /// What the interpreter would need there.
    fn state(&self, instr: usize) -> Vec<usize>;
    /// The operands of the end, and those of the phis that come next.
    fn end(&self, block: usize) -> Vec<usize>;
    fn end_state(&self, block: usize) -> Vec<usize>;
    /// Whether there is a poll at the end.
    fn polls(&self, block: usize) -> bool;
    fn is_reference(&self, value: usize) -> bool;
    /// None: it needs no local variable of its own.
    fn local_type(&self, value: usize) -> Option<ValType>;
    /// Whether a collection can happen during the instruction, which then goes on.
    fn can_collect(&self, instr: usize) -> bool;
    /// Whether a method is called each time.
    fn calls_method(&self, instr: usize) -> bool;
    /// Whether the instruction before it, a call, sets its value. What the interpreter would need of that
    /// call is read later than that.
    fn is_set_by_call(&self, _instr: usize) -> bool { false }
}

/// During which a collection can happen, and the method goes on afterwards.
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Call {
    Instr(usize),
    /// At the end of a block.
    Poll(usize),
}

pub(crate) struct Liveness {
    /// The references that are alive after each call, without its result.
    pub(crate) after: HashMap<Call, Vec<usize>>,
    /// By value: the index in `locals`.
    pub(crate) local: Vec<Option<usize>>,
    pub(crate) locals: Vec<ValType>,
    /// By value: the slot of a reference that the collector has to know at some time.
    pub(crate) slot: Vec<Option<usize>>,
    pub(crate) slots: usize,
    /// References that are alive during a call of a method: they are stored in their slots at once,
    /// and not only for calls that rarely happen.
    pub(crate) is_stored: BitSet,
    /// By block: the references whose local is right at its start.
    pub(crate) valid: Vec<BitSet>,
}

impl Liveness {
    pub(crate) fn compute(m: &impl Method) -> Self {
        let (values, blocks) = (m.values(), m.blocks());

        // Which are alive at the start and at the end of each block.
        let mut live_in = vec![BitSet::new(values); blocks];
        let mut live_out = live_in.clone();
        loop {
            let mut changed = false;
            for &b in m.order().iter().rev() {
                let mut live = BitSet::new(values);
                for s in m.succs(b) { live.union(&live_in[s]); }
                live_out[b] = live.clone();
                for v in m.end(b).into_iter().chain(m.end_state(b)) { live.insert(v); }
                for i in m.instrs(b).into_iter().rev() {
                    live.remove(i);
                    for u in m.operands(i).into_iter().chain(m.state(i)) { live.insert(u); }
                }
                for phi in m.phis(b) { live.remove(phi); }
                changed |= live_in[b].union(&live);
            }
            if !changed { break; }
        }

        // From where to where each is, in the order of the blocks. An instruction's result begins
        // before its operands end: it may be there before the last of them is read.
        let (mut start, mut end) = (vec![usize::MAX; values], vec![0; values]);
        let mut at = 0;
        let (mut after, mut has_slot, mut is_stored) = (HashMap::default(), BitSet::new(values), BitSet::new(values));
        for &b in m.order() {
            let mut mark = |v: usize, at: usize| { start[v] = start[v].min(at); end[v] = end[v].max(at); };
            for v in live_in[b].iter() { mark(v, at); }
            for phi in m.phis(b) { mark(phi, at); }
            for i in m.instrs(b) {
                at += 2;
                mark(i, if m.is_set_by_call(i) { at - 2 } else { at });
                for u in m.operands(i).into_iter().chain(m.state(i)) { mark(u, at + 1); }
            }
            at += 2;
            for v in m.end(b).into_iter().chain(m.end_state(b)) { mark(v, at + 1); }
            for v in live_out[b].iter() { mark(v, at + 1); }
            at += 2;

            // The references that calls find.
            let references = |live: &BitSet| live.iter().filter(|&v| m.is_reference(v)).collect::<Vec<_>>();
            let mut live = live_out[b].clone();
            for v in m.end(b) { live.insert(v); }
            if m.polls(b) { after.insert(Call::Poll(b), references(&live)); }
            for v in m.end_state(b) {
                live.insert(v);
                if m.is_reference(v) { has_slot.insert(v); }
            }
            for i in m.instrs(b).into_iter().rev() {
                live.remove(i);
                let of_state: Vec<_> = m.state(i).into_iter().filter(|&v| m.is_reference(v)).collect();
                for &v in &of_state { has_slot.insert(v); }
                if m.can_collect(i) {
                    let live = references(&live);
                    if m.calls_method(i) { for &v in live.iter().chain(&of_state) { is_stored.insert(v); } }
                    after.insert(Call::Instr(i), live);
                }
                for u in m.operands(i).into_iter().chain(m.state(i)) { live.insert(u); }
            }
        }
        for &v in after.values().flatten() { has_slot.insert(v); }

        let mut variables: Vec<_> = (0..values).filter(|&v| start[v] != usize::MAX).collect();
        variables.sort_by_key(|&v| start[v]);
        let (mut locals, mut slots) = (Places::default(), Places::default());
        let (mut local, mut slot) = (vec![None; values], vec![None; values]);
        for v in variables {
            if let Some(ty) = m.local_type(v) { local[v] = Some(locals.take(ty, start[v], end[v])); }
            if has_slot.contains(v) { slot[v] = Some(slots.take(ValType::I64, start[v], end[v])); }
        }

        let valid = Self::valid_references(m);
        Liveness { after, local, locals: locals.types, slot, slots: slots.types.len(), is_stored, valid }
    }

    /// A call of a method makes all locals with references wrong. A use makes the one right again.
    fn valid_references(m: &impl Method) -> Vec<BitSet> {
        let (blocks, values) = (m.blocks(), m.values());
        // What a block makes right, and whether it leaves the others as they are.
        let mut effects: Vec<_> = vec![(BitSet::new(values), false); blocks];
        for &b in m.order() {
            let (valid, calls) = &mut effects[b];
            for phi in m.phis(b) { valid.insert(phi); }
            for i in m.instrs(b) {
                for u in m.operands(i) { valid.insert(u); }
                if m.calls_method(i) { valid.clear(); *calls = true; }
                valid.insert(i);
            }
            for u in m.end(b) { valid.insert(u); }
        }
        let mut at_end: Vec<Option<BitSet>> = vec![None; blocks];
        let mut at_start = vec![BitSet::new(values); blocks];
        loop {
            let mut changed = false;
            for &b in m.order() {
                let preds = m.preds(b);
                let mut preds = preds.iter().filter_map(|&p| at_end[p].as_ref());
                let mut valid = preds.next().cloned().unwrap_or_else(|| BitSet::new(values));
                for p in preds { valid.intersect(p); }
                at_start[b] = valid.clone();
                let (makes, calls) = &effects[b];
                if *calls { valid = makes.clone(); } else { valid.union(makes); }
                if at_end[b].as_ref() != Some(&valid) { at_end[b] = Some(valid); changed = true; }
            }
            if !changed { break; }
        }
        at_start
    }
}

/// Of one kind, given to values that aren't alive at the same time.
#[derive(Default)]
struct Places {
    types: Vec<ValType>,
    /// By place: where its last value ends.
    ends: Vec<usize>,
}

impl Places {
    fn take(&mut self, ty: ValType, start: usize, end: usize) -> usize {
        let free = (0..self.types.len()).find(|&i| self.types[i] == ty && self.ends[i] < start);
        let place = free.unwrap_or_else(|| { self.types.push(ty); self.ends.push(0); self.types.len() - 1 });
        self.ends[place] = end;
        place
    }
}
