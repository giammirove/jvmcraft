//! Null checks that can't fail (NullCheckEliminator in c1_Optimizer).

use super::ir::*;
use crate::compiler::bit_set::BitSet;

struct NullCheckEliminator<'a> {
    ir: &'a mut Ir,
    /// By block: the values that aren't null at its start, once a predecessor is done.
    states: Vec<Option<BitSet>>,
    work: Vec<BlockId>,
}

/// `has_receiver`: the first parameter is the receiver, which isn't null.
pub(crate) fn eliminate_null_checks(ir: &mut Ir, has_receiver: bool) {
    let mut first = BitSet::new(ir.instrs.len());
    if has_receiver {
        let is_receiver = |v: &&Value| ir.instr(**v).node == Node::Param(0);
        if let Some(v) = ir.block(Ir::ENTRY).instrs.iter().find(is_receiver) { first.insert(v.idx()); }
    }
    let mut states = vec![None; ir.blocks.len()];
    states[0] = Some(first);
    let mut e = NullCheckEliminator { ir, states, work: vec![Ir::ENTRY] };
    while let Some(b) = e.work.pop() { e.block(b); }
    // What can't throw any more needs nothing for it.
    for v in ir.blocks.iter().flat_map(|b| &b.instrs) {
        let had_check = !ir.instr(*v).needs_null_check || !ir.instr(*v).needs_range_check;
        if had_check && !ir.instr(*v).can_trap(&ir.instrs) {
            let instr = &mut ir.instrs[v.idx()];
            instr.handlers.clear();
            instr.state = None;
        }
    }
}

impl NullCheckEliminator<'_> {
    fn merge_into(&mut self, b: BlockId, incoming: &BitSet) {
        let changed = match &mut self.states[b.idx()] {
            Some(state) => state.intersect(incoming),
            state => { *state = Some(incoming.clone()); true }
        };
        if changed && !self.work.contains(&b) { self.work.push(b); }
    }

    /// Can happen several times: the last one is right.
    fn block(&mut self, b: BlockId) {
        let mut not_null = self.states[b.idx()].clone().expect("a predecessor was done");
        for h in self.ir.block(b).handlers.clone() { self.merge_into(h, &not_null); }
        for v in self.ir.block(b).instrs.clone() {
            let instr = &mut self.ir.instrs[v.idx()];
            let checked = match instr.node {
                Node::LoadField { obj: x, .. } | Node::StoreField { obj: x, .. } | Node::ArrayLength(x) | Node::LoadIndexed { array: x, .. }
                | Node::StoreIndexed { array: x, .. } | Node::NullCheck(x) | Node::MonitorEnter(x) | Node::MonitorExit(x) => x,
                // Its value isn't null either.
                Node::GetClass(x) => { not_null.insert(v.idx()); x }
                Node::Invoke { has_receiver: true, ref args, .. } => args[0],
                Node::NewInstance(_) | Node::NewArray { .. } | Node::NewMultiArray { .. } | Node::ExceptionObject | Node::LoadConstant { .. }
                | Node::LockedObject | Node::CurrentThread => { not_null.insert(v.idx()); continue; }
                Node::CheckCast { obj, .. } => {
                    if not_null.contains(obj.idx()) { not_null.insert(v.idx()); }
                    continue;
                }
                _ => continue,
            };
            instr.needs_null_check = !not_null.contains(checked.idx());
            not_null.insert(checked.idx());
        }
        for s in self.ir.block(b).end.successors() { self.merge_into(s, &not_null); }
    }
}
