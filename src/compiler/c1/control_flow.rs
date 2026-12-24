//! A better block order and fewer jumps, once the code of the blocks is known
//! (ControlFlowOptimizer in c1_LinearScan).

use super::block_order::BlockOrder;
use super::ir::{BlockId, Ir};
use super::lir::*;

const SHORT_LOOP_SIZE: usize = 5;

/// The blocks that remain, in the order of the code.
pub(crate) fn optimize(ir: &Ir, blocks: &BlockOrder, lir: &mut Lir) -> Vec<BlockId> {
    let mut code = blocks.order.clone();
    for i in (0..code.len()).rev() {
        if blocks.is_loop_header[code[i].idx()] { reorder_short_loop(ir, blocks, &mut code, i); }
    }
    delete_empty_blocks(lir, &mut code);
    delete_unnecessary_jumps(lir, &code);
    code
}

/// Move the header of a short loop to its end, so that an iteration takes one
/// jump instead of two.
fn reorder_short_loop(ir: &Ir, blocks: &BlockOrder, code: &mut [BlockId], header: usize) {
    let depth = |b: BlockId| blocks.loop_depth[b.idx()];
    let max_end = (header + SHORT_LOOP_SIZE).min(code.len());
    let mut end = header + 1;
    while end < max_end && depth(code[end]) >= depth(code[header]) { end += 1; }
    if (end == code.len() || depth(code[end]) < depth(code[header]))
        && ir.block(code[end - 1]).end.successors() == [code[header]] { code[header..end].rotate_left(1); }
}

fn delete_empty_blocks(lir: &mut Lir, code: &mut Vec<BlockId>) {
    // Where a jump to a block ends up.
    let target = |lir: &Lir, mut b: BlockId| {
        while let [LirOp::Label(..), LirOp::Jump(to)] = lir.blocks[b.idx()][..] { b = to; }
        b
    };
    for &b in code.iter() {
        for i in 0..lir.blocks[b.idx()].len() {
            let mut op = lir.blocks[b.idx()][i].clone();
            match &mut op {
                LirOp::Jump(to) => *to = target(lir, *to),
                LirOp::Branch { to, unordered, .. } => {
                    *to = target(lir, *to);
                    if let Some(u) = unordered { *u = target(lir, *u); }
                }
                _ => continue,
            }
            lir.blocks[b.idx()][i] = op;
        }
    }
    code.retain(|&b| b == Ir::ENTRY || !matches!(lir.blocks[b.idx()][..], [LirOp::Label(..), LirOp::Jump(_)]));
}

fn delete_unnecessary_jumps(lir: &mut Lir, code: &[BlockId]) {
    for pair in code.windows(2) {
        let (ops, next) = (&mut lir.blocks[pair[0].idx()], pair[1]);
        let Some(&LirOp::Jump(to)) = ops.last() else { continue };
        if to == next {
            ops.pop();
        } else if let [.., LirOp::Branch { cond, to: branch_to, .. }, _] = &mut ops[..] {
            if *branch_to == next {
                *cond = cond.negate();
                *branch_to = to;
                ops.pop();
            }
        }
    }
}
