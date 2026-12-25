//! HIR as `wasm::liveness` wants it.

use super::block_order::BlockOrder;
use super::ir::*;
use crate::compiler::asm::wasm::ValType;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::options::Options;
use crate::compiler::wasm::liveness::Method;
use crate::compiler::wasm::macro_assembler::val_type;

pub(super) struct Hir<'a> { ir: &'a Ir, order: Vec<usize>, used: &'a [bool] }

impl<'a> Hir<'a> {
    pub(super) fn new(ir: &'a Ir, order: &BlockOrder, used: &'a [bool]) -> Self { Hir { ir, order: order.order.iter().map(|b| b.idx()).collect(), used } }
    fn instr(&self, i: usize) -> &Instr { &self.ir.instrs[i] }
    fn block(&self, b: usize) -> &'a Block { self.ir.block(BlockId(b as u32)) }
    fn is_variable(&self, v: Value) -> bool { !matches!(self.ir.instr(v).node, Node::Const(_)) }
    fn variables(&self, values: impl IntoIterator<Item = Value>) -> Vec<usize> { values.into_iter().filter(|&v| self.is_variable(v)).map(|v| v.idx()).collect() }
}

impl Method for Hir<'_> {
    fn order(&self) -> &[usize] { &self.order }
    fn blocks(&self) -> usize { self.ir.blocks.len() }
    fn values(&self) -> usize { self.ir.instrs.len() }
    fn preds(&self, block: usize) -> Vec<usize> { self.block(block).preds.iter().map(|b| b.idx()).collect() }
    fn succs(&self, block: usize) -> Vec<usize> { self.block(block).end.successors().into_iter().map(|b| b.idx()).collect() }
    fn phis(&self, block: usize) -> Vec<usize> { self.block(block).phis.iter().map(|p| p.idx()).filter(|&p| self.used[p]).collect() }
    fn instrs(&self, block: usize) -> Vec<usize> {
        self.block(block).instrs.iter().map(|v| v.idx()).filter(|&v| self.used[v] && !matches!(self.instr(v).node, Node::Const(_) | Node::Phi { .. })).collect()
    }
    fn operands(&self, instr: usize) -> Vec<usize> { self.variables(self.instr(instr).node.clone().operands_mut().map(|v| *v)) }
    fn state(&self, instr: usize) -> Vec<usize> { self.variables(self.ir.state_values(self.instr(instr).state)) }
    fn end(&self, block: usize) -> Vec<usize> {
        let mut end = self.block(block).end.clone();
        let mut all: Vec<_> = end.operands_mut().map(|v| *v).collect();
        if let End::Goto(to) = end { all.extend(self.phis(to.idx()).into_iter().map(|phi| self.ir.phi_operand(Value(phi as u32), BlockId(block as u32)))); }
        self.variables(all)
    }
    fn end_state(&self, block: usize) -> Vec<usize> { self.variables(self.ir.state_values(self.block(block).end_state)) }
    fn polls(&self, block: usize) -> bool { self.block(block).polls }
    fn is_reference(&self, value: usize) -> bool { self.instr(value).ty == BasicType::Object }
    fn local_type(&self, value: usize) -> Option<ValType> { if let Node::Param(_) = self.instr(value).node { None } else { val_type(self.instr(value).ty) } }
    fn can_collect(&self, instr: usize) -> bool {
        matches!(self.instr(instr).node, Node::Invoke { .. } | Node::NewInstance(_) | Node::NewArray { .. } | Node::NewMultiArray { .. } | Node::MonitorEnter(_)
            | Node::GetClass(_) | Node::RegisterFinalizer(_) | Node::LinkCallSite { .. } | Node::ArrayCopy { .. } | Node::CountEvent { bci: Some(_), .. })
            || Options::get().batch && matches!(self.instr(instr).node, Node::CountEvent { .. })
    }
    fn calls_method(&self, instr: usize) -> bool { matches!(self.instr(instr).node, Node::Invoke { .. }) }
}
