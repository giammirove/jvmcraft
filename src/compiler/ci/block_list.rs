//! The blocks of a method's bytecodes, before their contents (BlockListBuilder
//! in c1_GraphBuilder).

use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::bytecode_stream::{Bytecode, BytecodeStream};
use crate::compiler::ci::handler_table::HandlerTable;
use crate::compiler::Bailout;
use crate::runtime::oopmap::bytecodes::jump_targets;
use fxhash::FxHashMap as HashMap;
use std::collections::BTreeSet;

const MONITORENTER: u8 = 0xc2;

pub(crate) struct BytecodeBlock {
    pub(crate) bci: usize,
    /// With the exception handlers that cover an instruction of the block that can
    /// throw.
    pub(crate) successors: Vec<usize>,
    pub(crate) is_loop_header: bool,
    pub(crate) is_handler: bool,
    has_monitorenter: bool,
    /// Its last bytecode.
    pub(crate) end: usize,
    stores: BTreeSet<usize>,
}

/// Bytecodes::can_trap, and jumps back, where an asynchronous exception can come.
fn can_trap(code: &[u8], b: &Bytecode) -> bool {
    match b.op {
        // Array accesses, idiv, ldiv, irem, lrem, from getstatic to monitorexit,
        // multianewarray
        0x2e..=0x35 | 0x4f..=0x56 | 0x6c | 0x6d | 0x70 | 0x71 | 0xb2..=0xc3 | 0xc5 => true,
        _ => jump_targets(code, b.bci, 1 + b.operands.len()).targets.into_iter().any(|to| to <= b.bci),
    }
}

pub(crate) struct BlockList {
    /// In order of bci.
    pub(crate) blocks: Vec<BytecodeBlock>,
    pub(crate) by_bci: HashMap<usize, usize>,
    /// The reachable blocks, a block before its successors but for loops.
    pub(crate) reverse_post_order: Vec<usize>,
    /// Locals that loops store to: their headers need phis for them.
    pub(crate) requires_phi: BTreeSet<usize>,
}

impl BlockList {
    pub(crate) fn build(code: &[u8], handlers: &HandlerTable, osr_bci: Option<usize>, max_locals: usize) -> Result<Self, Bailout> {
        let mut list = Self::find_blocks(code, handlers, osr_bci)?;
        list.mark_loops(0)?;
        // From the OSR entry all locals have other values.
        if osr_bci.is_some() { list.requires_phi.extend(0..max_locals); }
        Ok(list)
    }
    /// The blocks that are reached from that at `bci`, with the loops as they are if a method
    /// begins there (ciTypeFlow for an osr_bci).
    pub(crate) fn build_from(bci: usize, code: &[u8], handlers: &HandlerTable) -> Result<Self, Bailout> {
        let mut list = Self::find_blocks(code, handlers, Some(bci))?;
        list.mark_loops(list.by_bci[&bci])?;
        Ok(list)
    }

    /// ciTypeFlow::clone_loop_heads: a loop whose first block can leave it gets a copy of that
    /// block at its end, for the jumps back. What comes behind the first block is the head then,
    /// so that the loop's test is at its end. `count`: how often control left a block, by its
    /// profile.
    pub(crate) fn clone_loop_heads(&mut self, entry: usize, count: impl Fn(&BytecodeBlock) -> u64) -> Result<(), Bailout> {
        let mut is_changed = false;
        for head in self.reverse_post_order.clone() {
            if !self.blocks[head].is_loop_header { continue; }
            let (tails, body) = self.innermost_loop(head, &count);
            let Some(new_head) = self.next_in_loop(head, &body) else { continue };
            if self.blocks[head].has_monitorenter || new_head == head { continue; }
            let clone = self.blocks.len();
            let original = &self.blocks[head];
            let copy = BytecodeBlock { bci: original.bci, successors: original.successors.clone(), is_loop_header: false, is_handler: original.is_handler,
                has_monitorenter: false, end: original.end, stores: original.stores.clone() };
            self.blocks.push(copy);
            for t in tails { for s in &mut self.blocks[t].successors { if *s == head { *s = clone; } } }
            is_changed = true;
        }
        if !is_changed { return Ok(()); }
        for b in &mut self.blocks { b.is_loop_header = false; }
        self.requires_phi.clear();
        self.mark_loops(entry)
    }
    /// The blocks that jump back to `head`, and all blocks of the loop, or of the innermost ones
    /// if several share the head (ciTypeFlow::clone_loop_head).
    fn innermost_loop(&self, head: usize, count: impl Fn(&BytecodeBlock) -> u64) -> (Vec<usize>, BitSet) {
        let n = self.blocks.len();
        let mut preds = vec![vec![]; n];
        let mut order = vec![usize::MAX; n];
        for (i, &b) in self.reverse_post_order.iter().enumerate() {
            order[b] = i;
            for &s in &self.blocks[b].successors { preds[s].push(b); }
        }
        // By jump back: what gets there without going through the head.
        let mut loops: Vec<(usize, BitSet, usize)> = preds[head].iter().filter(|&&t| order[t] >= order[head]).map(|&tail| {
            let (mut body, mut todo, mut size) = (BitSet::new(n), vec![tail], 1);
            body.insert(head);
            while let Some(b) = todo.pop() { if !body.contains(b) { body.insert(b); size += 1; todo.extend(&preds[b]); } }
            (tail, body, size)
        }).collect();
        loops.sort_by_key(|l| l.2);
        let total: u64 = loops.iter().map(|l| count(&self.blocks[l.0])).sum();
        let (mut tails, mut all, mut seen) = (vec![], BitSet::new(n), 0);
        for (tail, body, _) in loops {
            seen += count(&self.blocks[tail]);
            tails.push(tail);
            all.union(&body);
            if total == 0 || seen as f64 > total as f64 * 0.9 { break; }
        }
        (tails, all)
    }
    /// is_clonable_exit and looping_succ: where the loop goes on behind `head`, if it is the only
    /// such way.
    fn next_in_loop(&self, head: usize, body: &BitSet) -> Option<usize> {
        let (handlers, mut normal): (Vec<usize>, Vec<usize>) = self.blocks[head].successors.iter().partition(|&&s| self.blocks[s].is_handler);
        normal.sort_unstable();
        normal.dedup();
        if normal.len() > 2 || handlers.iter().any(|&h| body.contains(h)) { return None; }
        let mut inside = normal.into_iter().filter(|&s| body.contains(s));
        inside.next().filter(|_| inside.next().is_none())
    }
    /// Where control goes that leaves the block `from` for the bytecode at `bci`.
    pub(crate) fn successor(&self, from: Option<usize>, bci: usize) -> Option<usize> {
        let of_block = from.and_then(|b| self.blocks[b].successors.iter().copied().find(|&s| self.blocks[s].bci == bci));
        of_block.or_else(|| self.by_bci.get(&bci).copied())
    }

    fn find_blocks(code: &[u8], handlers: &HandlerTable, osr_bci: Option<usize>) -> Result<Self, Bailout> {
        let bytecodes: Vec<_> = BytecodeStream::new(code).collect();
        let mut starts = BTreeSet::from([0]);
        starts.extend(osr_bci);
        starts.extend(handlers.handlers());
        for b in &bytecodes {
            let len = 1 + b.operands.len();
            let flow = jump_targets(code, b.bci, len);
            if !flow.targets.is_empty() || !flow.fell_through {
                starts.extend(flow.targets);
                starts.insert(b.bci + len);
            }
        }
        starts.retain(|&s| s < code.len());

        let by_bci: HashMap<_, _> = starts.iter().enumerate().map(|(i, &bci)| (bci, i)).collect();
        let mut blocks: Vec<BytecodeBlock> = starts.iter()
            .map(|&bci| BytecodeBlock { bci, successors: vec![], is_loop_header: false, is_handler: false, has_monitorenter: false, end: bci, stores: BTreeSet::new() }).collect();
        let mut current = 0;
        for b in &bytecodes {
            if let Some(&i) = by_bci.get(&b.bci) { current = i; }
            blocks[current].stores.extend(b.stored_locals());
            blocks[current].has_monitorenter |= b.op == MONITORENTER;
            blocks[current].end = b.bci;
            let next = b.bci + 1 + b.operands.len();
            let flow = jump_targets(code, b.bci, next - b.bci);
            let falls = (flow.fell_through && by_bci.contains_key(&next)).then_some(next);
            for bci in flow.targets.into_iter().chain(falls) {
                blocks[current].successors.push(*by_bci.get(&bci).ok_or("jump into an instruction")?);
            }
            if can_trap(code, b) {
                for bci in handlers.covering(b.bci) {
                    let handler = by_bci[&bci];
                    blocks[handler].is_handler = true;
                    if !blocks[current].successors.contains(&handler) { blocks[current].successors.push(handler); }
                }
            }
        }

        Ok(BlockList { blocks, by_bci, reverse_post_order: vec![], requires_phi: BTreeSet::new() })
    }

    fn mark_loops(&mut self, entry: usize) -> Result<(), Bailout> {
        let n = self.blocks.len();
        let mut marker = LoopMarker { list: self, visited: BitSet::new(n), active: BitSet::new(n), loops: vec![BitSet::new(n); n], order: vec![] };
        marker.visit(entry);
        // What is left over belongs to a loop entered elsewhere than its header.
        let irreducible = !marker.loops[entry].is_empty();
        self.reverse_post_order = marker.order;
        self.reverse_post_order.reverse();
        if irreducible { Err("irreducible loop") } else { Ok(()) }
    }
}

struct LoopMarker<'a> {
    list: &'a mut BlockList,
    visited: BitSet,
    active: BitSet,
    /// By block: the loops, known by their headers, that contain it.
    loops: Vec<BitSet>,
    order: Vec<usize>,
}

impl LoopMarker<'_> {
    fn visit(&mut self, block: usize) {
        if self.visited.contains(block) {
            if self.active.contains(block) {
                self.list.blocks[block].is_loop_header = true;
                self.loops[block].insert(block);
            }
            return;
        }
        self.visited.insert(block);
        self.active.insert(block);
        let mut state = BitSet::new(self.list.blocks.len());
        for s in self.list.blocks[block].successors.clone().into_iter().rev() {
            self.visit(s);
            state.union(&self.loops[s]);
        }
        self.active.remove(block);
        self.order.push(block);
        if !state.is_empty() {
            let stores = self.list.blocks[block].stores.clone();
            self.list.requires_phi.extend(stores);
        }
        // The header is outside of its loop, for its predecessors.
        state.remove(block);
        self.loops[block] = state;
    }
}
