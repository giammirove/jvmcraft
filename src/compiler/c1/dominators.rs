//! ComputeLinearScanOrder::compute_dominators in c1_IR.

use super::block_order::BlockOrder;
use super::ir::*;

pub(crate) struct Dominators {
    /// By block: the immediate dominator. An exception can come before its block has done
    /// anything, so that of a handler is a dominator of the blocks that it covers. None
    /// if there is no such block, as for the entry.
    pub(crate) parent: Vec<Option<BlockId>>,
    /// By block: those that it dominates immediately, in the order of the code.
    pub(crate) children: Vec<Vec<BlockId>>,
    depth: Vec<usize>,
}

/// While they are computed: a block, or no block at all.
const NONE: usize = usize::MAX;

impl Dominators {
    pub(crate) fn compute(ir: &Ir, order: &BlockOrder) -> Self {
        let n = ir.blocks.len();
        let mut number = vec![0; n];
        for (i, b) in order.order.iter().enumerate() { number[b.idx()] = i; }
        let mut parent: Vec<Option<usize>> = vec![None; n];
        let common = |parent: &[Option<usize>], mut a: usize, mut b: usize| {
            while a != b {
                if a == NONE || b == NONE { return NONE; }
                let later = if number[a] > number[b] { &mut a } else { &mut b };
                *later = parent[*later].expect("a dominator comes earlier");
            }
            a
        };
        loop {
            let mut changed = false;
            for &b in &order.order {
                let block = ir.block(b);
                let known = |p: &&BlockId| parent[p.idx()].is_some();
                let from = block.preds.iter().filter(known).map(|p| p.idx())
                    .chain(block.exception_preds.iter().filter_map(|p| parent[p.idx()]));
                let new = if b == Ir::ENTRY { NONE } else { from.reduce(|x, y| common(&parent, x, y)).expect("a predecessor comes earlier") };
                changed |= parent[b.idx()].replace(new) != Some(new);
            }
            if !changed { break; }
        }
        let parent: Vec<_> = parent.into_iter().map(|p| p.filter(|&p| p != NONE).map(|p| BlockId(p as u32))).collect();
        let (mut children, mut depth) = (vec![vec![]; n], vec![0; n]);
        for &b in &order.order {
            if let Some(p) = parent[b.idx()] {
                children[p.idx()].push(b);
                depth[b.idx()] = depth[p.idx()] + 1;
            }
        }
        Dominators { parent, children, depth }
    }

    /// Whether `b` is reached only through the end of `a`, or is the same.
    pub(crate) fn dominates(&self, a: BlockId, mut b: BlockId) -> bool {
        while self.depth[b.idx()] > self.depth[a.idx()] { b = self.parent[b.idx()].expect("has a depth"); }
        a == b
    }
}
