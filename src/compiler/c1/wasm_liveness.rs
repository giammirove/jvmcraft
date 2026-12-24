//! Where the values of a method are in WebAssembly: each has a local variable, which others
//! share when it is dead. The collector doesn't see those. So a reference that is alive during a
//! call also has a slot in the frame, and is read from there before its next use.

use super::block_order::BlockOrder;
use super::ir::*;
use crate::compiler::asm::wasm::ValType;
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::signature::BasicType;
use fxhash::FxHashMap as HashMap;

pub(super) fn val_type(ty: BasicType) -> Option<ValType> {
    match ty {
        BasicType::Int | BasicType::Object => Some(ValType::I32),
        BasicType::Long => Some(ValType::I64),
        BasicType::Float => Some(ValType::F32),
        BasicType::Double => Some(ValType::F64),
        BasicType::Void => None,
    }
}

/// During which a collection can happen, and the method goes on afterwards.
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub(super) enum Call {
    Instr(Value),
    /// At the end of a block.
    Poll(BlockId),
}

pub(super) struct Liveness {
    pub(super) used: Vec<bool>,
    /// The references that are alive after each call, without its result.
    pub(super) after: HashMap<Call, Vec<Value>>,
    /// By value: the index in `locals`. None: it is a constant, a parameter, or not used.
    pub(super) local: Vec<Option<usize>>,
    pub(super) locals: Vec<ValType>,
    /// By value: the slot of a reference that the collector has to know at some time.
    pub(super) slot: Vec<Option<usize>>,
    pub(super) slots: usize,
    /// References that are alive during a call of a method: they are stored in their slots at once,
    /// and not only for calls that rarely happen.
    pub(super) is_stored: BitSet,
    /// By block: the references whose local is right at its start.
    pub(super) valid: Vec<BitSet>,
}

/// Whether a method is called each time.
fn calls_method(node: &Node) -> bool { matches!(node, Node::Invoke { .. }) }
/// Whether a collection can happen during the instruction, which then goes on.
fn can_collect(node: &Node) -> bool {
    matches!(node, Node::Invoke { .. } | Node::NewInstance(_) | Node::NewArray { .. } | Node::NewMultiArray { .. } | Node::MonitorEnter(_)
        | Node::GetClass(_) | Node::RegisterFinalizer(_) | Node::LinkCallSite { .. } | Node::ArrayCopy { .. })
}

struct Uses<'a> { ir: &'a Ir, used: &'a [bool] }

impl Uses<'_> {
    fn is_variable(&self, v: Value) -> bool { !matches!(self.ir.instr(v).node, Node::Const(_)) }
    fn is_reference(&self, v: Value) -> bool { self.ir.instr(v).ty == BasicType::Object && self.is_variable(v) }
    fn state(&self, id: Option<StateId>) -> impl Iterator<Item = Value> + '_ { self.ir.state_values(id).filter(|&v| self.is_variable(v)) }
    fn operands(&self, v: Value) -> Vec<Value> { self.ir.instr(v).node.clone().operands_mut().map(|v| *v).filter(|&v| self.is_variable(v)).collect() }
    /// Those that run, in order.
    fn instrs(&self, b: BlockId) -> impl DoubleEndedIterator<Item = Value> + '_ {
        self.ir.block(b).instrs.iter().copied().filter(|&v| self.used[v.idx()] && !matches!(self.ir.instr(v).node, Node::Const(_) | Node::Phi { .. }))
    }
    fn phis(&self, b: BlockId) -> impl Iterator<Item = Value> + '_ { self.ir.block(b).phis.iter().copied().filter(|p| self.used[p.idx()]) }
    /// The operands of the end, and those of the phis that come next.
    fn end(&self, b: BlockId) -> Vec<Value> {
        let mut end = self.ir.block(b).end.clone();
        let mut all: Vec<_> = end.operands_mut().map(|v| *v).collect();
        if let End::Goto(to) = end { all.extend(self.phis(to).map(|phi| self.ir.phi_operand(phi, b))); }
        all.retain(|&v| self.is_variable(v));
        all
    }
}

impl Liveness {
    pub(super) fn compute(ir: &Ir, order: &BlockOrder) -> Self {
        let (values, blocks) = (ir.instrs.len(), ir.blocks.len());
        let used = ir.used_values();
        let uses = Uses { ir, used: &used };

        // Which are alive at the start and at the end of each block.
        let mut live_in = vec![BitSet::new(values); blocks];
        let mut live_out = live_in.clone();
        loop {
            let mut changed = false;
            for &b in order.order.iter().rev() {
                let mut live = BitSet::new(values);
                for s in ir.block(b).end.successors() { live.union(&live_in[s.idx()]); }
                live_out[b.idx()] = live.clone();
                for v in uses.end(b).into_iter().chain(uses.state(ir.block(b).end_state)) { live.insert(v.idx()); }
                for v in uses.instrs(b).rev() {
                    live.remove(v.idx());
                    for u in uses.operands(v).into_iter().chain(uses.state(ir.instr(v).state)) { live.insert(u.idx()); }
                }
                for phi in uses.phis(b) { live.remove(phi.idx()); }
                changed |= live_in[b.idx()].union(&live);
            }
            if !changed { break; }
        }

        // From where to where each is, in the order of the blocks. An instruction's result begins
        // before its operands end: it may be there before the last of them is read.
        let (mut start, mut end) = (vec![usize::MAX; values], vec![0; values]);
        let mut at = 0;
        let (mut after, mut has_slot, mut is_stored) = (HashMap::default(), BitSet::new(values), BitSet::new(values));
        for &b in &order.order {
            let mut mark = |v: Value, at: usize| { start[v.idx()] = start[v.idx()].min(at); end[v.idx()] = end[v.idx()].max(at); };
            for v in live_in[b.idx()].iter() { mark(Value(v as u32), at); }
            for phi in uses.phis(b) { mark(phi, at); }
            for v in uses.instrs(b) {
                at += 2;
                mark(v, at);
                for u in uses.operands(v).into_iter().chain(uses.state(ir.instr(v).state)) { mark(u, at + 1); }
            }
            at += 2;
            for v in uses.end(b).into_iter().chain(uses.state(ir.block(b).end_state)) { mark(v, at + 1); }
            for v in live_out[b.idx()].iter() { mark(Value(v as u32), at + 1); }
            at += 2;

            // The references that calls find.
            let references = |live: &BitSet| live.iter().map(|v| Value(v as u32)).filter(|&v| uses.is_reference(v)).collect::<Vec<_>>();
            let mut live = live_out[b.idx()].clone();
            for v in uses.end(b) { live.insert(v.idx()); }
            if ir.block(b).polls { after.insert(Call::Poll(b), references(&live)); }
            for v in uses.state(ir.block(b).end_state) {
                live.insert(v.idx());
                if uses.is_reference(v) { has_slot.insert(v.idx()); }
            }
            for v in uses.instrs(b).rev() {
                let instr = ir.instr(v);
                live.remove(v.idx());
                let of_state: Vec<_> = uses.state(instr.state).filter(|&v| uses.is_reference(v)).collect();
                for v in &of_state { has_slot.insert(v.idx()); }
                if can_collect(&instr.node) {
                    let live = references(&live);
                    if calls_method(&instr.node) { for v in live.iter().chain(&of_state) { is_stored.insert(v.idx()); } }
                    after.insert(Call::Instr(v), live);
                }
                for u in uses.operands(v).into_iter().chain(uses.state(instr.state)) { live.insert(u.idx()); }
            }
        }
        for v in after.values().flatten() { has_slot.insert(v.idx()); }

        let mut variables: Vec<_> = (0..values).filter(|&v| start[v] != usize::MAX).collect();
        variables.sort_by_key(|&v| start[v]);
        let (mut locals, mut slots) = (Places::default(), Places::default());
        let (mut local, mut slot) = (vec![None; values], vec![None; values]);
        for v in variables {
            let Instr { ty, ref node, .. } = ir.instrs[v];
            let Some(ty) = val_type(ty) else { continue };
            if !matches!(node, Node::Param(_)) { local[v] = Some(locals.take(ty, start[v], end[v])); }
            if has_slot.contains(v) { slot[v] = Some(slots.take(ty, start[v], end[v])); }
        }

        let valid = Self::valid_references(&uses, order, values);
        Liveness { after, local, locals: locals.types, slot, slots: slots.types.len(), is_stored, valid, used }
    }

    /// A call of a method makes all locals with references wrong. A use makes the one right again.
    fn valid_references(uses: &Uses, order: &BlockOrder, values: usize) -> Vec<BitSet> {
        let blocks = uses.ir.blocks.len();
        // What a block makes right, and whether it leaves the others as they are.
        let effects: Vec<_> = (0..blocks).map(|b| {
            let b = BlockId(b as u32);
            let (mut valid, mut calls) = (BitSet::new(values), false);
            for phi in uses.phis(b) { valid.insert(phi.idx()); }
            for v in uses.instrs(b) {
                for u in uses.operands(v) { valid.insert(u.idx()); }
                if calls_method(&uses.ir.instr(v).node) { valid = BitSet::new(values); calls = true; }
                valid.insert(v.idx());
            }
            for u in uses.end(b) { valid.insert(u.idx()); }
            (valid, calls)
        }).collect();
        let mut at_end: Vec<Option<BitSet>> = vec![None; blocks];
        let mut at_start = vec![BitSet::new(values); blocks];
        loop {
            let mut changed = false;
            for &b in &order.order {
                let mut preds = uses.ir.block(b).preds.iter().filter_map(|p| at_end[p.idx()].as_ref());
                let mut valid = preds.next().cloned().unwrap_or_else(|| BitSet::new(values));
                for p in preds { valid.intersect(p); }
                at_start[b.idx()] = valid.clone();
                let (makes, calls) = &effects[b.idx()];
                if *calls { valid = makes.clone(); } else { valid.union(makes); }
                if at_end[b.idx()].as_ref() != Some(&valid) { at_end[b.idx()] = Some(valid); changed = true; }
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
