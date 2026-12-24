//! Simpler control flow (CE_Eliminator and BlockMerger in c1_Optimizer), before critical
//! edges are split.

use super::canonicalizer::canonicalize_if;
use super::ir::*;
use super::lir::is_float;
use crate::compiler::ci::signature::BasicType;

/// IR::optimize_blocks
pub(crate) fn optimize_blocks(ir: &mut Ir) {
    let all = || (0..ir.blocks.len() as u32).map(BlockId);
    let (first, second) = (all(), all());
    let mut found = false;
    for b in first { found |= eliminate_conditional_expression(ir, b).is_some(); }
    if found { ir.eliminate_redundant_phis(); }
    for b in second { while merge_with_successor(ir, b) || simplify_if(ir, b).is_some() {} }
    let blocks = std::mem::take(&mut ir.blocks).into_iter().map(Some).collect();
    ir.set_blocks(blocks, Ir::ENTRY);
    ir.eliminate_redundant_phis();
}

/// Replace the end of a block, for its successors too.
fn set_end(ir: &mut Ir, b: BlockId, end: End) {
    for s in std::mem::replace(&mut ir.blocks[b.idx()].end, end).successors() { ir.blocks[s.idx()].preds.retain(|&p| p != b); }
    for s in ir.block(b).end.successors() { ir.blocks[s.idx()].preds.push(b); }
}

fn constant(ir: &Ir, v: Value) -> Option<Const> { match ir.instr(v).node { Node::Const(c) => Some(c), _ => None } }

/// CE_Eliminator::block_do: `x < y ? a : b` whose branches do nothing else.
fn eliminate_conditional_expression(ir: &mut Ir, b: BlockId) -> Option<()> {
    let End::If { cond, x, y, then, otherwise, .. } = ir.block(b).end else { return None };
    if !matches!(ir.instr(x).ty, BasicType::Int | BasicType::Object) { return None; }
    let only_goes_to = |s: BlockId| {
        let block = ir.block(s);
        let End::Goto(to) = block.end else { return None };
        let is_empty = !block.polls && block.phis.is_empty() && block.preds == [b] && block.exception_states.is_empty()
            && block.instrs.iter().all(|&v| constant(ir, v).is_some());
        is_empty.then_some(to)
    };
    let to = only_goes_to(then)?;
    if only_goes_to(otherwise)? != to { return None; }
    let &[phi] = &ir.block(to).phis[..] else { return None };
    let Node::Phi { slot: slot @ StateSlot::Stack(i), .. } = ir.instr(phi).node else { return None };
    let ty = ir.instr(phi).ty;
    if is_float(ty) { return None; }

    let (a, c) = (ir.phi_operand(phi, then), ir.phi_operand(phi, otherwise));
    debug_assert!(ir.block(then).exit.get(slot).is_some());
    let value = if a == c { a } else {
        let block = ir.block(b);
        let v = Instr::new(ty, Node::IfOp { cond, x, y, then: a, otherwise: c }, block.end_scope, block.end_bci);
        let v = ir.add_instr(v);
        ir.blocks[b.idx()].instrs.push(v);
        v
    };
    let mut exit = ir.block(then).exit.clone();
    exit.stack[i] = value;
    ir.blocks[b.idx()].exit = exit;
    // Nothing reaches the branches any more.
    for s in [then, otherwise] { set_end(ir, s, End::Deoptimize); }
    set_end(ir, b, End::Goto(to));
    Some(())
}

/// BlockMerger::try_merge
fn merge_with_successor(ir: &mut Ir, b: BlockId) -> bool {
    let End::Goto(s) = ir.block(b).end else { return false };
    let next = ir.block(s);
    if ir.block(b).polls || s == b || next.preds != [b] || !next.phis.is_empty() || !next.exception_states.is_empty() { return false; }
    let next = next.clone();
    set_end(ir, s, End::Deoptimize);
    set_end(ir, b, next.end);
    let block = &mut ir.blocks[b.idx()];
    block.instrs.extend(next.instrs);
    for h in next.handlers { if !block.handlers.contains(&h) { block.handlers.push(h); } }
    (block.end_scope, block.end_bci, block.end_state, block.end_handlers) = (next.end_scope, next.end_bci, next.end_state, next.end_handlers);
    (block.polls, block.exit) = (next.polls, next.exit);
    true
}

/// An If on a conditional expression with constants, as from a method that returns a
/// boolean, becomes one on the expression's condition.
fn simplify_if(ir: &mut Ir, b: BlockId) -> Option<()> {
    let End::If { cond, x, y, then, otherwise, .. } = ir.block(b).end else { return None };
    let Node::IfOp { cond: inner, x, y: z, then: a, otherwise: c } = ir.instr(x).node else { return None };
    let (Const::Int(y), Const::Int(a), Const::Int(c)) = (constant(ir, y)?, constant(ir, a)?, constant(ir, c)?) else { return None };
    let target = |v| if cond.holds(v, y) { then } else { otherwise };
    let end = canonicalize_if(&ir.instrs, inner, x, z, target(a), target(c));
    set_end(ir, b, end);
    Some(())
}
