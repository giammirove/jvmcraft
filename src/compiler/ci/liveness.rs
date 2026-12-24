//! Which locals the interpreter may still read (HotSpot's MethodLiveness). Compiled
//! code has to keep only these for deoptimization.

use super::bytecode_stream::{Bytecode, BytecodeStream};
use super::handler_table::HandlerTable;
use crate::compiler::bit_set::{BitSet, BitSets, Bits};
use crate::runtime::oopmap::bytecodes::{fast, jump_targets};

pub(crate) struct MethodLiveness {
    /// The index of each bytecode by its bci.
    index: Vec<u32>,
    /// By bytecode: the locals that are live before it.
    live: BitSets,
}

impl MethodLiveness {
    pub(crate) fn compute(code: &[u8], handlers: &HandlerTable, max_locals: usize) -> Self {
        const NONE: u32 = u32::MAX;
        let bytecodes: Vec<Bytecode> = BytecodeStream::new(code).collect();
        let mut index = vec![NONE; code.len() + 1];
        for (i, b) in bytecodes.iter().enumerate() { index[b.bci] = i as u32; }
        // Where control goes from each, and behind that, to which handlers: up to these places.
        let (mut successors, mut ends): (Vec<u32>, Vec<[u32; 2]>) = (vec![], Vec::with_capacity(bytecodes.len()));
        for b in &bytecodes {
            let next = b.bci + 1 + b.operands.len();
            let flow = jump_targets(code, b.bci, next - b.bci);
            let to = |bci: usize| index.get(bci).copied().filter(|&i| i != NONE);
            successors.extend(flow.targets.into_iter().chain(flow.fell_through.then_some(next)).filter_map(to));
            let normal = successors.len() as u32;
            successors.extend(handlers.covering(b.bci).into_iter().filter_map(to));
            ends.push([normal, successors.len() as u32]);
        }

        let (mut live, mut before) = (BitSets::new(bytecodes.len(), max_locals), BitSet::new(max_locals));
        loop {
            let mut changed = false;
            for (i, b) in bytecodes.iter().enumerate().rev() {
                let start = if i == 0 { 0 } else { ends[i - 1][1] };
                let [normal, end] = ends[i];
                before.clear();
                for &s in &successors[start as usize..normal as usize] { before.union(&live[s as usize]); }
                for l in b.stored_locals() { before.remove(l); }
                for l in b.loaded_locals() { before.insert(l); }
                // MethodLiveness::BasicBlock::compute_gen_kill_single: it registers the receiver.
                if code[b.bci] == fast::RETURN_REGISTER_FINALIZER { before.insert(0); }
                for &h in &successors[normal as usize..end as usize] { before.union(&live[h as usize]); }
                changed |= live[i].union(&before);
            }
            if !changed { return MethodLiveness { index, live }; }
        }
    }

    /// Those live before the bytecode at `bci`.
    pub(crate) fn at(&self, bci: usize) -> &Bits { &self.live[self.index[bci] as usize] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_liveness() {
        // 0: lconst_0, 1: lstore_1, 2: iload_0, 3: ifeq 10, 6: iinc 0 -1, 9: nop,
        // 10: lload_1, 11: lreturn
        let code = [0x09, 0x40, 0x1a, 0x99, 0, 7, 0x84, 0, 0xff, 0, 0x1f, 0xad];
        let liveness = MethodLiveness::compute(&code, &HandlerTable::default(), 4);
        let at = |bci| liveness.at(bci).iter().collect::<Vec<_>>();
        assert_eq!((at(0), at(2), at(6), at(10), at(11)), (vec![0], vec![0, 1, 2], vec![0, 1, 2], vec![1, 2], vec![]));
    }
}
