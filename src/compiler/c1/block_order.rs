//! The order of the blocks in the code, and their loops (ComputeLinearScanOrder
//! in c1_IR). Critical edges are split.

use crate::compiler::bit_set::BitSet;
use super::ir::*;

pub(crate) struct BlockOrder {
    pub(crate) order: Vec<BlockId>,
    // By block:
    pub(crate) loop_depth: Vec<u32>,
    /// The innermost loop.
    pub(crate) loop_index: Vec<Option<usize>>,
    pub(crate) is_loop_header: Vec<bool>,
    /// Ends with a jump back to the header of its loop.
    pub(crate) is_loop_end: Vec<bool>,
    /// By loop, inner ones first: its blocks.
    pub(crate) loops: Vec<BitSet>,
}

impl BlockOrder {
    pub(crate) fn compute(ir: &Ir) -> Self {
        let n = ir.blocks.len();
        let mut o = BlockOrder {
            order: vec![],
            loop_depth: vec![0; n],
            loop_index: vec![None; n],
            is_loop_header: vec![false; n],
            is_loop_end: vec![false; n],
            loops: vec![],
        };
        let mut edges = EdgeCounter { ir, visited: BitSet::new(n), active: BitSet::new(n), forward_branches: vec![0; n], loop_ends: vec![], headers: vec![] };
        edges.count(Ir::ENTRY, None);
        let EdgeCounter { mut forward_branches, loop_ends, headers, .. } = edges;

        // mark_loops
        o.loops = vec![BitSet::new(n); headers.len()];
        for &h in &headers { o.is_loop_header[h.idx()] = true; }
        for &end in &loop_ends {
            o.is_loop_end[end.idx()] = true;
            let header = ir.block(end).end.successors()[0];
            let blocks = &mut o.loops[headers.iter().position(|&h| h == header).expect("a loop end jumps to a header")];
            blocks.insert(end.idx());
            let mut work = vec![end];
            while let Some(b) = work.pop() {
                if b == header { continue; }
                for &p in ir.block(b).preds.iter().chain(&ir.block(b).exception_preds) {
                    if !blocks.contains(p.idx()) { blocks.insert(p.idx()); work.push(p); }
                }
            }
        }
        // assign_loop_depth
        for b in 0..n {
            let containing: Vec<_> = (0..headers.len()).filter(|&l| o.loops[l].contains(b)).collect();
            o.loop_depth[b] = containing.len() as u32;
            o.loop_index[b] = containing.first().copied();
        }

        // compute_order: a block once all branches forward to it are done, the
        // one with the highest weight next.
        let mut work = vec![Ir::ENTRY];
        while let Some(b) = work.pop() {
            o.order.push(b);
            // An edge back wasn't counted: it goes to a block that is done.
            for s in ir.block(b).successors_and_handlers() {
                forward_branches[s.idx()] -= 1;
                if forward_branches[s.idx()] == 0 {
                    let at = work.partition_point(|&w| o.weight(ir, w) <= o.weight(ir, s));
                    work.insert(at, s);
                }
            }
        }
        o
    }

    fn weight(&self, ir: &Ir, b: BlockId) -> (u32, bool, bool, bool, bool) {
        let block = ir.block(b);
        let returns = |b: &Block| matches!(b.end, End::Return(_));
        let ends_method = returns(block) || matches!(block.end, End::Goto(s) if returns(ir.block(s)));
        (self.loop_depth[b.idx()], !self.is_loop_header[b.idx()], !self.is_loop_end[b.idx()], block.critical_edge_split, !ends_method)
    }
}

struct EdgeCounter<'a> {
    ir: &'a Ir,
    visited: BitSet,
    active: BitSet,
    forward_branches: Vec<i32>,
    loop_ends: Vec<BlockId>,
    /// Inner loops first.
    headers: Vec<BlockId>,
}

impl EdgeCounter<'_> {
    fn count(&mut self, b: BlockId, parent: Option<BlockId>) {
        if self.active.contains(b.idx()) {
            // An exception edge can't be split, so what it goes back to doesn't
            // count as a loop.
            if self.ir.block(b).exception_states.is_empty() { self.loop_ends.extend(parent); }
            return;
        }
        self.forward_branches[b.idx()] += 1;
        if self.visited.contains(b.idx()) { return; }
        self.visited.insert(b.idx());
        self.active.insert(b.idx());
        for s in self.ir.block(b).successors_and_handlers().into_iter().rev() { self.count(s, Some(b)); }
        self.active.remove(b.idx());
        if self.loop_ends.iter().any(|&e| self.ir.block(e).end.successors()[0] == b) { self.headers.push(b); }
    }
}
