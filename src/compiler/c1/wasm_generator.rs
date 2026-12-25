//! From HIR to WebAssembly.

use super::block_order::BlockOrder;
use super::dominators::Dominators;
use super::ir::*;
use super::wasm_liveness::Hir;
use crate::class_loader::class_file::{CallSiteLink, ClassFile, ResolvedCallSite, STATIC_FIELD_OFFSET_BASE};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::wasm::{Access, Atomic, Function, Local, Op, Shared, Truncate, ValType};
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::ci::intrinsics::Update;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::code::nmethod::{CompiledCode, DebugInfo, FrameState, Resume, ValueSource};
use crate::compiler::options::Options;
use crate::compiler::method_data::{row_cells, NULL_SEEN_CELL, TYPE_PROFILE_WIDTH};
use crate::compiler::policy::InvocationCounter;
use crate::compiler::runtime::stubs;
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::runtime::Environment;
use crate::compiler::wasm::{blocks::Blocks, liveness::{Call, Liveness}, macro_assembler::*};
use crate::compiler::Bailout;
use crate::runtime::arraycopy::generic_arraycopy;
use crate::runtime::types::{ElemType, Slot};
use std::mem::{offset_of, size_of};

/// Of a place that calls something.
struct Info<'a> {
    scope: ScopeId,
    bci: usize,
    handlers: &'a [ExceptionEdge],
    state: Option<StateId>,
    after: Resume,
    /// The references that are needed behind it, if a collection can happen.
    live: Vec<usize>,
    deoptimizes: bool,
}

struct C1Generator<'a> {
    c: Code<'a>,
    blocks: Blocks,
    ir: &'a Ir,
    used: &'a [bool],
    live: Liveness,
    /// By index in `Liveness::locals`.
    locals: Vec<Local>,
    first_lock: usize,
    /// The first of the slots for `CallPlace::values`.
    first_value: usize,
    /// The references whose local is right.
    valid: BitSet,
}

/// The code, without the way over LIR: the browser allocates the registers.
pub(super) fn generate(method: &MethodInfo, osr_bci: Option<usize>, ir: Ir, order: &BlockOrder, env: &Environment) -> Result<CompiledCode, Bailout> {
    if ir.blocks.len() > MAX_BLOCKS { return Err("too many blocks"); }
    let ids = |blocks: &[BlockId]| blocks.iter().map(|b| b.idx()).collect::<Vec<_>>();
    let preds: Vec<_> = ir.blocks.iter().map(|b| ids(&b.preds)).collect();
    let children = Dominators::compute(&ir, order).children.iter().map(|c| ids(c)).collect();
    let blocks = Blocks::new(&ids(&order.order), &preds, children, |b| match ir.blocks[b].end {
        End::Switch { .. } => true,
        End::If { then, otherwise, .. } => then == otherwise,
        _ => false,
    })?;
    let used = ir.used_values();
    let live = Liveness::compute(&Hir::new(&ir, order, &used));
    let mut c = Code::new(Signature::of_code(method, osr_bci), env)?;
    let locals = live.locals.iter().map(|&ty| c.f.new_local(ty)).collect();
    let first_lock = live.slots;
    let original_pc = first_lock + ir.lock_count();
    c.slots = original_pc + 1;
    let mut g = C1Generator { c, blocks, ir: &ir, used: &used, valid: BitSet::new(ir.instrs.len()), live, locals, first_lock, first_value: original_pc + 1 };
    while let Some(b) = g.blocks.next(&mut g.c.f) { g.block(BlockId(b as u32)); }

    let c = g.c;
    let Finished { code, begin, debug_info, frame_size } = c.finish(method, osr_bci.is_some())?;
    let is_loaded = |address| ir.blocks.iter().flat_map(|b| &b.instrs).any(|v| used[v.idx()] && ir.instr(*v).node == Node::LoadConstant { address });
    let objects = ir.objects.iter().map(|o| is_loaded(o.address())).collect::<Vec<_>>().into_iter().zip(ir.objects).filter(|(is, _)| *is).map(|(_, o)| o).collect();
    Ok(CompiledCode { code, begin, debug_info, frame_size, unwind: UNWIND, deoptimization: DEOPTIMIZATION, original_pc: 8 * original_pc, dependencies: ir.dependencies, objects })
}

impl<'a> Generator<'a> for C1Generator<'a> {
    type Value = Value;
    type Site = Info<'a>;

    fn code(&mut self) -> &mut Code<'a> { &mut self.c }
    fn is_predicate(info: &Info) -> bool { info.deoptimizes }
    fn ty(&self, v: Value) -> BasicType { self.ir.instr(v).ty }
    fn get(&mut self, v: Value) {
        match self.ir.instr(v).node {
            Node::Const(Const::Int(n)) => self.c.f.i32(n),
            Node::Const(Const::Long(n)) => self.c.f.i64(n),
            Node::Const(Const::Float(n)) => self.c.f.f32(n),
            Node::Const(Const::Double(n)) => self.c.f.f64(n),
            Node::Const(Const::Null) => self.c.f.i32(0),
            _ => { let local = self.local(v).expect("not a constant"); self.c.f.get(local); }
        }
    }
    fn add_call(&mut self, info: &Info) -> CallPlace<Value> {
        let ir = self.ir;
        let (mut values, mut references): (Vec<(Value, usize)>, Vec<Value>) = (vec![], info.live.iter().map(|&v| Value(v as u32)).collect());
        let mut source = |v: Value| {
            let Instr { ty, ref node, .. } = *ir.instr(v);
            (ty, match node {
                Node::Const(c) => ValueSource::Constant(c.bits()),
                _ if ty == BasicType::Object => {
                    references.push(v);
                    ValueSource::Frame(8 * self.slot(v) as i32)
                }
                _ => {
                    let slot = values.iter().find(|known| known.0 == v).map(|known| known.1).unwrap_or_else(|| {
                        let slot = self.first_value + values.len();
                        values.push((v, slot));
                        slot
                    });
                    ValueSource::Frame(8 * slot as i32)
                }
            })
        };
        let states = ir.nested_states(info.state).map(|DeoptState { state, kind, .. }| FrameState {
            locals: state.locals.iter().map(|v| v.map(&mut source)).collect(),
            stack: state.stack.iter().map(|&v| source(v)).collect(),
            resume: match kind {
                StateKind::Before => Resume::Reexecute,
                StateKind::After => info.after,
                StateKind::Exception => Resume::Throw,
                StateKind::Call => Resume::Call,
            },
            locked: Box::default(),
        }).collect();
        references.sort();
        references.dedup();
        let locks: Box<[_]> = ir.locks(info.scope).map(|lock| lock.map(|lock| 8 * (self.first_lock + lock) as i32)).collect();
        let pc_offset = FIRST_CALL + self.c.debug_info.len();
        self.c.slots = self.c.slots.max(self.first_value + values.len());
        self.c.debug_info.push(DebugInfo {
            pc_offset,
            positions: ir.positions(info.scope, info.bci).collect(),
            oops: references.iter().map(|&v| 8 * self.slot(v) as i32).chain(locks.iter().flatten().copied()).collect(),
            locks,
            // The interpreter runs them.
            handlers: info.handlers.iter().map(|e| ((e.depth, e.handler_bci), DEOPTIMIZATION)).collect(),
            states,
            objects: Box::default(),
        });
        CallPlace { return_address: self.c.begin + pc_offset, values, references }
    }
    fn store_references(&mut self, call: &CallPlace<Value>) {
        for &v in &call.references { if !self.live.is_stored.contains(v.idx()) { self.store_slot(v); } }
    }
    fn store_values(&mut self, call: &CallPlace<Value>) {
        for &(v, slot) in &call.values {
            self.c.f.get(self.c.frame);
            self.get(v);
            to_bits(&mut self.c.f, self.ir.instr(v).ty);
            self.c.f.access(Access::I64Store, slot_offset(slot));
        }
    }
    fn load_references(&mut self, info: &Info) {
        for &v in &info.live { if self.valid.contains(v) { self.load_slot(Value(v as u32)); } }
    }
}

impl<'a> C1Generator<'a> {
    // Control flow.

    fn block(&mut self, b: BlockId) {
        let ir = self.ir;
        self.valid = self.live.valid[b.idx()].clone();
        let block = ir.block(b);
        for &phi in &block.phis {
            if self.used[phi.idx()] { self.has_value(phi); }
        }
        for &v in &block.instrs {
            if self.used[v.idx()] { self.value(v); }
        }
        self.end(b);
    }

    fn end(&mut self, b: BlockId) {
        let ir = self.ir;
        let block = ir.block(b);
        let info = Info { scope: block.end_scope, bci: block.end_bci, handlers: &block.end_handlers, state: block.end_state, after: Resume::Reexecute, live: vec![], deoptimizes: false };
        if block.polls {
            // Without fast allocations each poll collects too.
            if self.c.env.fast_allocation {
                self.c.f.address(self.c.env.poll_word());
                self.c.f.access(Access::I32Load, 0);
            } else {
                self.c.f.i32(1);
            }
            self.c.f.if_();
            self.call_vm(VmCall::Safepoint, [Argument::Number(0); 2], &Info { live: self.live.after[&Call::Poll(b.idx())].clone(), handlers: info.handlers, ..info });
            self.c.f.op(Op::End);
        }
        for v in block.end.clone().operands_mut() { self.ensure(*v); }
        match block.end {
            End::Goto(to) => {
                self.move_to_phis(b, to);
                self.blocks.goto(to.idx());
            }
            End::If { cond, x, y, unordered, then, otherwise, profile } => {
                if let Some((taken, not_taken)) = profile {
                    self.c.f.address(taken);
                    self.c.f.address(not_taken);
                    self.compare(cond, x, y, unordered);
                    self.c.f.op(Op::Select);
                    self.count();
                }
                if then == otherwise { return self.blocks.goto(then.idx()); }
                self.compare(cond, x, y, unordered);
                self.blocks.branch(&mut self.c.f, then.idx(), otherwise.idx());
            }
            End::Switch { tag, ref cases, default, profile } => {
                if let Some(cells) = profile { self.profile_switch(tag, cases, cells); }
                self.switch(tag, cases, default);
            }
            End::Throw(v) => self.leave(VmCall::Throw, [Argument::Value(v), Argument::Number(0)], &info),
            End::Deoptimize => self.leave(VmCall::UncommonTrap, [Argument::Number(TrapReason::Unresolved as usize), Argument::Number(0)], &info),
            End::Return(value) => {
                if let Some(v) = value { self.get(v); }
                self.c.f.op(Op::Return);
            }
        }
    }

    fn switch(&mut self, tag: Value, cases: &[(i32, BlockId)], default: BlockId) {
        let depth = |g: &Self, to: BlockId| g.blocks.depth_of(to.idx()).expect("each target of a switch has a label");
        let to_default = depth(self, default);
        if let (Some(&(low, _)), Some(&(high, _))) = (cases.first(), cases.last()) {
            let count = high as i64 - low as i64 + 1;
            if count <= 4 * cases.len() as i64 + 8 {
                let mut depths = vec![to_default; count as usize];
                for &(key, to) in cases { depths[(key as i64 - low as i64) as usize] = depth(self, to); }
                self.get(tag);
                self.c.f.i32(low);
                self.c.f.op(Op::I32Sub);
                return self.c.f.br_table(&depths, to_default);
            }
        }
        for (low, high, to) in switch_ranges(cases, default) {
            self.get(tag);
            self.c.f.i32(low);
            if low == high { self.c.f.op(Op::I32Eq); } else {
                self.c.f.op(Op::I32Sub);
                self.c.f.i32(high.wrapping_sub(low));
                self.c.f.op(Op::I32LeU);
            }
            let to = depth(self, to);
            self.c.f.br_if(to);
        }
        self.c.f.br(to_default);
    }

    /// LIRGenerator::move_to_phi
    fn move_to_phis(&mut self, from: BlockId, to: BlockId) {
        let phis = self.ir.block(to).phis.iter().copied().filter(|p| self.used[p.idx()]);
        let moves: Vec<_> = phis.map(|phi| (phi, self.ir.phi_operand(phi, from))).collect();
        for &(_, v) in &moves { self.ensure(v); }
        let moves: Vec<_> = moves.into_iter().filter(|&(phi, v)| self.local(v) != self.local(phi)).collect();
        for &(_, v) in &moves { self.get(v); }
        for &(phi, _) in moves.iter().rev() {
            let local = self.local(phi).expect("a phi has a local");
            self.c.f.set(local);
        }
    }

    // Values.

    fn is_constant(&self, v: Value) -> bool { matches!(self.ir.instr(v).node, Node::Const(_)) }
    fn constant(&self, v: Value) -> Option<i64> { match self.ir.instr(v).node { Node::Const(c) => c.as_integer(), _ => None } }

    /// None: a constant.
    fn local(&self, v: Value) -> Option<Local> {
        match self.ir.instr(v).node {
            Node::Const(_) => None,
            Node::Param(i) => Some(FIRST_ARGUMENT + i as u32),
            _ => Some(self.locals[self.live.local[v.idx()].expect("a value that is used")]),
        }
    }
    /// Make the local of a reference right.
    fn ensure(&mut self, v: Value) {
        if self.ty(v) != BasicType::Object || self.is_constant(v) || self.valid.contains(v.idx()) { return; }
        self.load_slot(v);
        self.valid.insert(v.idx());
    }
    /// The value is on the stack.
    fn set(&mut self, v: Value) {
        let local = self.local(v).expect("an instruction with a value");
        self.c.f.set(local);
        self.has_value(v);
    }
    /// Its local has just got it.
    fn has_value(&mut self, v: Value) {
        self.valid.insert(v.idx());
        if self.live.is_stored.contains(v.idx()) { self.store_slot(v); }
    }

    fn slot(&self, v: Value) -> usize { self.live.slot[v.idx()].expect("a reference that is alive during a call") }
    fn store_slot(&mut self, v: Value) {
        self.c.f.get(self.c.frame);
        self.get(v);
        self.c.f.op(Op::I64ExtendI32U);
        self.c.f.access(Access::I64Store, slot_offset(self.slot(v)));
    }
    fn load_slot(&mut self, v: Value) {
        self.c.f.get(self.c.frame);
        self.c.f.access(Access::I32Load, slot_offset(self.slot(v)));
        let local = self.local(v).expect("a reference in a slot");
        self.c.f.set(local);
    }

    // Calls.










    // Instructions.

    /// The condition of two values on the stack. If they are floating-point ones and unordered, it is
    /// `unordered`.
    fn compare(&mut self, cond: Cond, x: Value, y: Value, unordered: bool) {
        let ty = self.ty(x);
        if !is_float(ty) {
            if self.constant(y) == Some(0) && matches!(cond, Cond::Eq | Cond::Ne) {
                self.get(x);
                self.c.f.op(if ty == BasicType::Long { Op::I64Eqz } else { Op::I32Eqz });
                if cond == Cond::Ne { self.c.f.op(Op::I32Eqz); }
                return;
            }
            self.get(x);
            self.get(y);
            return self.c.f.op(comparison(cond, ty == BasicType::Long, false));
        }
        let mut test = |cond: Cond| {
            self.get(x);
            self.get(y);
            self.c.f.op(match (cond, ty) {
                (Cond::Eq, BasicType::Float) => Op::F32Eq,
                (Cond::Ne, BasicType::Float) => Op::F32Ne,
                (Cond::Lt, BasicType::Float) => Op::F32Lt,
                (Cond::Ge, BasicType::Float) => Op::F32Ge,
                (Cond::Gt, BasicType::Float) => Op::F32Gt,
                (Cond::Le, BasicType::Float) => Op::F32Le,
                (Cond::Eq, _) => Op::F64Eq,
                (Cond::Ne, _) => Op::F64Ne,
                (Cond::Lt, _) => Op::F64Lt,
                (Cond::Ge, _) => Op::F64Ge,
                (Cond::Gt, _) => Op::F64Gt,
                (Cond::Le, _) => Op::F64Le,
            });
        };
        // Only Ne holds for unordered values.
        if unordered == (cond == Cond::Ne) { return test(cond); }
        if matches!(cond, Cond::Eq | Cond::Ne) {
            test(Cond::Lt);
            test(Cond::Gt);
            self.c.f.op(Op::I32Or);
            if cond == Cond::Eq { self.c.f.op(Op::I32Eqz); }
        } else {
            test(cond.negate());
            self.c.f.op(Op::I32Eqz);
        }
    }


    fn value(&mut self, v: Value) {
        let ir = self.ir;
        let Instr { ty, ref node, scope, bci, ref handlers, state, needs_null_check, needs_range_check, deoptimizes, .. } = *ir.instr(v);
        if matches!(node, Node::Const(_) | Node::Phi { .. }) { return; }
        for operand in node.clone().operands_mut() { self.ensure(*operand); }
        let after = if matches!(node, Node::RegisterFinalizer(_)) { Resume::Return } else { Resume::After { result: ty, in_vm_result: false } };
        let live = self.live.after.get(&Call::Instr(v.idx())).cloned().unwrap_or_default();
        let info = Info { scope, bci, handlers, state, after, live, deoptimizes };
        // Of a check in front of a call.
        let for_check = Info { live: vec![], ..info };
        let none = [Argument::Number(0); 2];
        let [temp, temp1, _] = self.c.temps;
        match *node {
            Node::Const(_) | Node::Phi { .. } => {}
            Node::Param(_) => self.has_value(v),
            Node::Arith { op, x, y } => { self.arith(ty, op, x, y, &info); self.set(v); }
            Node::Negate(x) => {
                match ty {
                    BasicType::Float => { self.get(x); self.c.f.op(Op::F32Neg); }
                    BasicType::Double => { self.get(x); self.c.f.op(Op::F64Neg); }
                    BasicType::Long => { self.c.f.i64(0); self.get(x); self.c.f.op(Op::I64Sub); }
                    _ => { self.c.f.i32(0); self.get(x); self.c.f.op(Op::I32Sub); }
                }
                self.set(v);
            }
            Node::Shift { op, x, count } => {
                self.get(x);
                self.get(count);
                if ty == BasicType::Long {
                    self.c.f.op(Op::I64ExtendI32U);
                    self.c.f.op(match op { ShiftOp::Shl => Op::I64Shl, ShiftOp::Shr => Op::I64ShrS, ShiftOp::Ushr => Op::I64ShrU });
                } else {
                    self.c.f.op(match op { ShiftOp::Shl => Op::I32Shl, ShiftOp::Shr => Op::I32ShrS, ShiftOp::Ushr => Op::I32ShrU });
                }
                self.set(v);
            }
            Node::Convert { op, x } => { self.get(x); self.convert(op); self.set(v); }
            Node::Sqrt(x) => { self.get(x); self.c.f.op(Op::F64Sqrt); self.set(v); }
            Node::CallLeaf { function, ref args } => {
                for &a in args { self.get(a); }
                let params: Vec<_> = args.iter().filter_map(|&a| val_type(self.ty(a))).collect();
                self.c.call_rust(function, &params, val_type(ty));
                self.set(v);
            }
            Node::Compare { op, x, y } => {
                // For a long: (x > y) + (x >= y) - 1. If one is NaN, both are 0.
                let (first, second) = if op == CompareOp::NanIsGreater { (Cond::Lt, Cond::Le) } else { (Cond::Gt, Cond::Ge) };
                if op == CompareOp::NanIsGreater { self.c.f.i32(1); }
                self.compare(first, x, y, false);
                self.compare(second, x, y, false);
                self.c.f.op(Op::I32Add);
                if op != CompareOp::NanIsGreater { self.c.f.i32(1); }
                self.c.f.op(Op::I32Sub);
                self.set(v);
            }
            Node::IfOp { cond, x, y, then, otherwise } => {
                self.get(then);
                self.get(otherwise);
                self.compare(cond, x, y, false);
                self.c.f.op(Op::Select);
                self.set(v);
            }
            Node::RangeCheckPredicate { cond, unsigned, x, y } => {
                self.get(x);
                self.get(y);
                self.c.f.op(comparison(cond, false, unsigned));
                self.leave_if(VmCall::PredicateFailed, none, &info);
            }
            Node::LoadConstant { address } => self.load_static(v, address, false),
            Node::LoadStatic { address, volatile } => self.load_static(v, address, volatile),
            Node::StoreStatic { address, value, volatile, modified_oops } => {
                self.c.f.address(address);
                self.get(value);
                match (self.ty(value), volatile) {
                    (BasicType::Int, false) => self.c.f.access(Access::I32Store, 0),
                    (BasicType::Int, true) => self.c.f.atomic(Atomic::I32Store, 0),
                    (ty, _) => {
                        to_bits(&mut self.c.f, ty);
                        if volatile { self.c.f.atomic(Atomic::I64Store, 0) } else { self.c.f.access(Access::I64Store, 0) }
                    }
                }
                if let Some(flag) = modified_oops {
                    self.c.f.address(flag as usize);
                    self.c.f.i32(1);
                    self.c.f.access(Access::I32Store8, 0);
                }
            }
            Node::LoadField { obj, field, volatile } => {
                if needs_null_check { self.null_check(obj, &info); }
                self.get(obj);
                self.c.load(field.ty(), field.offset() as u32, volatile);
                self.set(v);
            }
            Node::StoreField { obj, field, value, volatile } => {
                if needs_null_check { self.null_check(obj, &info); }
                self.get(obj);
                self.get(value);
                self.c.store(field.ty(), field.offset() as u32, volatile);
                if field.ty() == ElemType::Ref {
                    self.get(obj);
                    self.c.mark_card(field.offset() as u32);
                }
            }
            Node::ArrayLength(x) => {
                if needs_null_check { self.null_check(x, &info); }
                self.get(x);
                self.c.f.access(Access::I32Load, ARRAY_LENGTH);
                self.set(v);
            }
            Node::LoadIndexed { array, index, elem } => {
                let offset = self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                self.c.load(elem, offset, false);
                self.set(v);
            }
            Node::StoreIndexed { array, index, elem, value } => {
                if elem == ElemType::Ref && !self.is_constant(value) {
                    // The checks of the array come first.
                    self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                    self.c.f.op(Op::Drop);
                    self.store_check(array, value, &info);
                    let offset = self.element(array, index, elem, false, false, &info);
                    self.c.f.tee(temp);
                    self.get(value);
                    self.c.store(elem, offset, false);
                    self.c.f.get(temp);
                    self.c.mark_card(offset);
                    return;
                }
                let offset = self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                self.get(value);
                if elem == ElemType::Byte && !self.constant(value).is_some_and(|n| n & 1 == n) {
                    // It can be an array of booleans.
                    self.c.f.i32(1);
                    self.c.f.op(Op::I32And);
                    self.get(value);
                    self.get(array);
                    self.c.f.access(Access::I32Load, KLASS);
                    self.c.f.access(Access::I32Load8U, offset_of!(ClassFile, array_elem) as u32);
                    self.c.f.i32(ElemType::Boolean as i32);
                    self.c.f.ops(&[Op::I32Eq, Op::Select]);
                }
                // Null needs no mark.
                self.c.store(elem, offset, false);
            }
            Node::NewInstance(klass) => { self.new_instance(klass, &info); self.set(v); }
            Node::NewArray { klass, length } => { self.new_array(klass, length, &info); self.set(v); }
            Node::NewMultiArray { klass, ref lengths } => {
                let arguments: Vec<_> = [Argument::Number(klass as usize), Argument::Number(lengths.len())].into_iter().chain(lengths.iter().map(|&l| Argument::Value(l))).collect();
                self.call_vm_with_more(VmCall::NewMultiArray, &arguments, &info);
                self.c.get_result();
                self.c.f.op(Op::I32WrapI64);
                self.set(v);
            }
            Node::CheckCast { obj, klass } => {
                self.check_cast(obj, klass, VmCall::CheckCast, &info);
                self.get(obj);
                self.set(v);
            }
            Node::CheckReceiver { obj, klass } => self.check_cast(obj, klass, VmCall::CheckReceiver, &info),
            Node::InstanceOf { obj, klass } => {
                self.c.f.address(klass as usize);
                self.c.f.set(temp1);
                let result = self.local(v).expect("a value");
                self.is_instance(result, temp1, obj, Some(klass), Argument::Number(klass as usize), &info);
                self.has_value(v);
            }
            Node::IsInstance { klass, obj } => {
                self.get(klass);
                self.c.f.op(Op::I32WrapI64);
                self.c.f.set(temp1);
                let result = self.local(v).expect("a value");
                self.is_instance(result, temp1, obj, None, Argument::Value(klass), &info);
                self.has_value(v);
            }
            Node::Invoke { target, has_receiver, ref args } => {
                let is_checked = has_receiver && !matches!(target, CallTarget::LinkTo { linker: Linker::Static, .. });
                if is_checked && needs_null_check { self.null_check(args[0], &for_check); }
                let result = (ty != BasicType::Void).then(|| self.local(v).expect("a value"));
                self.call_method(target, args, ty, result, &info);
                self.valid.clear();
                if result.is_some() { self.has_value(v); }
            }
            Node::MonitorEnter(x) | Node::MonitorExit(x) => {
                if needs_null_check { self.null_check(x, &for_check); }
                let (function, call) = match node {
                    Node::MonitorEnter(_) => (stubs::lock_object as usize, VmCall::MonitorEnter),
                    _ => (stubs::unlock_object as usize, VmCall::MonitorExit),
                };
                self.c.f.get(THREAD);
                self.argument(Argument::Value(x));
                self.c.call_rust(function, &[ValType::I32, ValType::I64], Some(ValType::I32));
                self.c.f.op(Op::I32Eqz);
                self.c.f.if_();
                self.call_vm(call, [Argument::Value(x), Argument::Number(0)], &info);
                self.c.f.op(Op::End);
            }
            Node::GetClass(x) => {
                if needs_null_check { self.null_check(x, &for_check); }
                self.get(x);
                self.c.f.access(Access::I32Load, KLASS);
                self.c.f.access(Access::I32Load, offset_of!(ClassFile, java_mirror) as u32);
                self.c.f.tee(temp);
                self.c.f.op(Op::I32Eqz);
                self.c.f.if_();
                self.call_vm(VmCall::Mirror, [Argument::Value(x), Argument::Number(0)], &info);
                self.c.f.get(self.c.long_temp);
                self.c.f.op(Op::I32WrapI64);
                self.c.f.set(temp);
                self.c.f.op(Op::End);
                self.c.f.get(temp);
                self.set(v);
            }
            Node::LinkCallSite { class, index } => {
                // SAFETY: classes stay as long as the VM.
                let link = unsafe { &*class }.resolved_indy.cell(index).as_ptr();
                self.c.f.block();
                self.c.f.address(link as usize);
                self.c.f.access(Access::I32Load, 0);
                self.c.f.tee(temp);
                self.c.f.if_();
                self.c.f.get(temp);
                self.c.f.access(Access::I32Load8U, 0);
                self.c.f.op(Op::I32Eqz);
                self.c.f.br_if(1);
                self.c.f.op(Op::End);
                self.call_vm(VmCall::LinkCallSite, [Argument::Number(class as usize), Argument::Number(index)], &info);
                self.c.f.get(self.c.long_temp);
                self.c.f.op(Op::I32WrapI64);
                self.c.f.set(temp);
                self.c.f.op(Op::End);
                self.c.f.get(temp);
                self.c.f.op(Op::I64ExtendI32U);
                self.set(v);
            }
            Node::Appendix(x) => {
                self.get(x);
                self.c.f.op(Op::I32WrapI64);
                self.c.f.access(Access::I32Load, (CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, appendix)) as u32);
                self.set(v);
            }
            Node::RegisterFinalizer(x) => {
                self.get(x);
                self.c.f.access(Access::I32Load, KLASS);
                self.c.f.access(Access::I32Load8U, offset_of!(ClassFile, has_finalizer) as u32);
                self.c.f.if_();
                self.call_vm(VmCall::RegisterFinalizer, [Argument::Value(x), Argument::Number(0)], &info);
                self.c.f.op(Op::End);
            }
            Node::CurrentThread => {
                self.c.f.get(THREAD);
                self.c.f.access(Access::I32Load, THREAD_OBJECT);
                self.set(v);
            }
            Node::ArrayCopy { method, ref args } => {
                self.c.f.get(THREAD);
                for &a in args {
                    self.get(a);
                    if self.ty(a) == BasicType::Object { self.c.f.op(Op::I64ExtendI32U); }
                }
                self.c.call_rust(generic_arraycopy as usize, &[ValType::I32, ValType::I64, ValType::I32, ValType::I64, ValType::I32, ValType::I32], Some(ValType::I32));
                self.c.f.op(Op::I32Eqz);
                self.c.f.if_();
                self.call_method(CallTarget::Method(method), args, BasicType::Void, None, &info);
                self.load_references(&info);
                self.c.f.op(Op::End);
            }
            Node::UnsafeGet { obj, offset, elem, volatile } => {
                let offset = self.unsafe_address(obj, offset);
                self.c.load(elem, offset, volatile);
                self.set(v);
            }
            Node::UnsafePut { obj, offset, elem, value, volatile } => {
                let offset = self.unsafe_address(obj, offset);
                self.c.f.tee(temp);
                self.get(value);
                self.c.store(elem, offset, volatile);
                if elem == ElemType::Ref {
                    self.c.f.get(temp);
                    self.c.mark_card(offset);
                }
            }
            Node::CompareAndSet { obj, offset, elem, expected, new } => {
                let offset = self.unsafe_address(obj, offset);
                self.c.f.tee(temp);
                for x in [expected, new] {
                    self.get(x);
                    if elem == ElemType::Ref { self.c.compress(); }
                }
                self.c.f.atomic(if elem == ElemType::Long { Atomic::I64Cmpxchg } else { Atomic::I32Cmpxchg }, offset);
                self.get(expected);
                if elem == ElemType::Ref { self.c.compress(); }
                self.c.f.op(if elem == ElemType::Long { Op::I64Eq } else { Op::I32Eq });
                self.set(v);
                if elem == ElemType::Ref {
                    self.c.f.get(temp);
                    self.c.mark_card(offset);
                }
            }
            Node::GetAndUpdate { obj, offset, elem, update, value } => {
                let offset = self.unsafe_address(obj, offset);
                self.c.f.tee(temp);
                self.get(value);
                if elem == ElemType::Ref { self.c.compress(); }
                self.c.f.atomic(match (update, elem) {
                    (Update::Add, ElemType::Long) => Atomic::I64Add,
                    (Update::Add, _) => Atomic::I32Add,
                    (Update::Set, ElemType::Long) => Atomic::I64Xchg,
                    (Update::Set, _) => Atomic::I32Xchg,
                }, offset);
                if elem == ElemType::Ref { self.c.decompress(); }
                self.set(v);
                if elem == ElemType::Ref {
                    self.c.f.get(temp);
                    self.c.mark_card(offset);
                }
            }
            Node::NotStaticField { obj, offset, class } => {
                self.get(offset);
                self.c.f.i64(STATIC_FIELD_OFFSET_BASE);
                self.c.f.op(Op::I64GeS);
                self.c.f.if_();
                self.get(obj);
                self.c.f.if_();
                self.get(obj);
                self.c.f.access(Access::I32Load, KLASS);
                self.c.f.address(class as usize);
                self.c.f.op(Op::I32Eq);
                self.leave_if(VmCall::PredicateFailed, none, &info);
                self.c.f.ops(&[Op::End, Op::End]);
            }
            Node::Fence { .. } => self.c.f.fence(),
            Node::SetLockedObject(x) => {
                self.c.f.get(self.c.frame);
                self.get(x);
                self.c.f.op(Op::I64ExtendI32U);
                self.c.f.access(Access::I64Store, slot_offset(self.lock_slot(v)));
            }
            Node::LockedObject => {
                self.c.f.get(self.c.frame);
                self.c.f.access(Access::I32Load, slot_offset(self.lock_slot(v)));
                self.set(v);
            }
            Node::OsrLocal { buffer, index } => {
                self.get(buffer);
                self.c.f.op(Op::I32WrapI64);
                self.c.f.access(Access::I64Load, (index * size_of::<Slot>()) as u32);
                from_bits(&mut self.c.f, ty);
                self.set(v);
            }
            Node::NullCheck(x) => if needs_null_check { self.null_check(x, &info); },
            Node::NullAssert(x) => {
                self.get(x);
                self.leave_if(VmCall::UncommonTrap, [Argument::Number(TrapReason::NullAssert as usize), Argument::Number(0)], &info);
            }
            Node::ProfileCount { address } => { self.c.f.address(address); self.count(); }
            Node::ProfileType { obj, profile, is_type_check } => self.profile_type(obj, profile, is_type_check),
            // The compiled method goes on whatever the policy says. With -Xbatch it would have to wait there.
            Node::CountEvent { method, bci: None, counter, mask } if !Options::get().batch => {
                self.c.f.get(THREAD);
                self.c.f.address(counter);
                self.c.f.i32(mask as i32);
                self.c.f.address(method as usize);
                self.c.f.address(self.c.begin);
                self.c.call_shared(Shared::CountInvocation, &[ValType::I32; 5], None, |f| {
                    let count = f.new_local(ValType::I32);
                    f.get(1);
                    f.get(1);
                    f.access(Access::I32Load, 0);
                    f.i32(InvocationCounter::STEP);
                    f.op(Op::I32Add);
                    f.tee(count);
                    f.access(Access::I32Store, 0);
                    f.get(count);
                    f.get(2);
                    f.ops(&[Op::I32And, Op::I32Eqz]);
                    f.if_();
                    for i in [THREAD, 3, 4] { f.get(i); }
                    call_rust(f, stubs::invocation_event as usize, &[ValType::I32; 3], None);
                    f.op(Op::End);
                });
            }
            Node::CountEvent { method, bci, counter, mask } => {
                self.c.f.address(counter);
                self.c.f.address(counter);
                self.c.f.access(Access::I32Load, 0);
                self.c.f.i32(InvocationCounter::STEP);
                self.c.f.op(Op::I32Add);
                self.c.f.tee(temp);
                self.c.f.access(Access::I32Store, 0);
                self.c.f.get(temp);
                self.c.f.i32(mask as i32);
                self.c.f.ops(&[Op::I32And, Op::I32Eqz]);
                self.c.f.if_();
                self.call_vm(VmCall::CounterOverflow, [Argument::Number(method as usize), Argument::Number(bci.map_or(0, |bci| bci + 1))], &info);
                self.c.f.op(Op::End);
            }
            Node::ExceptionObject => unreachable!("an exception handler"),
        }
    }

    /// One more in the cell of a profile whose address is on the stack.
    fn count(&mut self) {
        let cell = self.c.temps[2];
        self.c.f.tee(cell);
        self.c.f.get(cell);
        self.c.f.access(Access::I64Load, 0);
        self.c.f.i64(1);
        self.c.f.op(Op::I64Add);
        self.c.f.access(Access::I64Store, 0);
    }
    /// LIR_Assembler::type_profile_helper
    fn profile_type(&mut self, obj: Value, cells: usize, is_type_check: bool) {
        self.get(obj);
        self.c.f.address(cells);
        let kind = if is_type_check { Shared::ProfileTypeCheck } else { Shared::ProfileType };
        self.c.call_shared(kind, &[ValType::I32; 2], None, |f| {
            let (obj, cells, klass) = (0, 1, f.new_local(ValType::I32));
            let offset = |cell: usize| 8 * cell as u32;
            // One more in a cell, and return.
            let count = |f: &mut Function, cell: usize| {
                f.get(cells);
                f.get(cells);
                f.access(Access::I64Load, offset(cell));
                f.i64(1);
                f.op(Op::I64Add);
                f.access(Access::I64Store, offset(cell));
                f.op(Op::Return);
            };
            if is_type_check {
                f.get(obj);
                f.op(Op::I32Eqz);
                f.if_();
                f.get(cells);
                f.i64(1);
                f.access(Access::I64Store, offset(NULL_SEEN_CELL));
                f.ops(&[Op::Return, Op::End]);
            }
            f.get(obj);
            f.access(Access::I32Load, KLASS);
            f.set(klass);
            for (class, times) in (0..TYPE_PROFILE_WIDTH).map(row_cells) {
                f.get(cells);
                f.access(Access::I32Load, offset(class));
                f.get(klass);
                f.op(Op::I32Eq);
                f.if_();
                count(f, times);
                f.op(Op::End);
            }
            for (class, times) in (0..TYPE_PROFILE_WIDTH).map(row_cells) {
                f.get(cells);
                f.access(Access::I32Load, offset(class));
                f.op(Op::I32Eqz);
                f.if_();
                f.get(cells);
                f.get(klass);
                f.op(Op::I64ExtendI32U);
                f.access(Access::I64Store, offset(class));
                f.get(cells);
                f.i64(1);
                f.access(Access::I64Store, offset(times));
                f.ops(&[Op::Return, Op::End]);
            }
            count(f, 0);
        });
    }
    /// The first cell is that of the default.
    fn profile_switch(&mut self, tag: Value, cases: &[(i32, BlockId)], cells: usize) {
        let cell = self.c.temps[0];
        self.c.f.address(cells);
        self.c.f.set(cell);
        if cases.windows(2).all(|k| k[0].0.checked_add(1) == Some(k[1].0)) {
            let low = cases.first().map_or(0, |c| c.0);
            // cells + 8 * (tag - low + 1), if there is such a case.
            self.c.f.address(cells + 8);
            self.get(tag);
            self.c.f.i32(low);
            self.c.f.op(Op::I32Sub);
            self.c.f.i32(3);
            self.c.f.ops(&[Op::I32Shl, Op::I32Add]);
            self.c.f.address(cells);
            self.get(tag);
            self.c.f.i32(low);
            self.c.f.op(Op::I32Sub);
            self.c.f.i32(cases.len() as i32);
            self.c.f.ops(&[Op::I32LtU, Op::Select]);
            self.c.f.set(cell);
        } else {
            for (i, &(key, _)) in cases.iter().enumerate() {
                self.c.f.address(cells + 8 * (1 + i));
                self.c.f.get(cell);
                self.get(tag);
                self.c.f.i32(key);
                self.c.f.ops(&[Op::I32Eq, Op::Select]);
                self.c.f.set(cell);
            }
        }
        self.c.f.get(cell);
        self.count();
    }

    /// That of the synchronized method which the instruction is in.
    fn lock_slot(&self, v: Value) -> usize { self.first_lock + self.ir.locks(self.ir.instr(v).scope).next().flatten().expect("a synchronized method") }

    fn arith(&mut self, ty: BasicType, op: ArithOp, x: Value, y: Value, info: &Info<'a>) {
        let is_long = ty == BasicType::Long;
        let divides = matches!(op, ArithOp::Div | ArithOp::Rem);
        if divides && !is_float(ty) {
            let divisor = self.constant(y).filter(|&n| n != 0);
            if divisor.is_none() {
                self.get(y);
                self.c.f.op(if is_long { Op::I64Eqz } else { Op::I32Eqz });
                self.leave_if(VmCall::ThrowDivisionByZero, [Argument::Number(0); 2], info);
            }
            // The least number divided by -1 doesn't fit.
            if op == ArithOp::Div && divisor.is_none_or(|n| n == -1) {
                let negate = |g: &mut Self| if is_long { g.c.f.i64(0); g.get(x); g.c.f.op(Op::I64Sub); } else { g.c.f.i32(0); g.get(x); g.c.f.op(Op::I32Sub); };
                if divisor.is_some() { return negate(self); }
                self.get(y);
                if is_long { self.c.f.i64(-1); self.c.f.op(Op::I64Eq); } else { self.c.f.i32(-1); self.c.f.op(Op::I32Eq); }
                self.c.f.if_with(if is_long { ValType::I64 } else { ValType::I32 });
                negate(self);
                self.c.f.op(Op::Else);
                self.get(x);
                self.get(y);
                self.c.f.op(if is_long { Op::I64DivS } else { Op::I32DivS });
                return self.c.f.op(Op::End);
            }
        }
        self.get(x);
        self.get(y);
        match ty {
            BasicType::Float | BasicType::Double => {
                let is_double = ty == BasicType::Double;
                self.c.f.op(match op {
                    ArithOp::Add => if is_double { Op::F64Add } else { Op::F32Add },
                    ArithOp::Sub => if is_double { Op::F64Sub } else { Op::F32Sub },
                    ArithOp::Mul => if is_double { Op::F64Mul } else { Op::F32Mul },
                    ArithOp::Div => if is_double { Op::F64Div } else { Op::F32Div },
                    ArithOp::Rem if is_double => return self.c.call_rust(stubs::drem as usize, &[ValType::F64; 2], Some(ValType::F64)),
                    ArithOp::Rem => return self.c.call_rust(stubs::frem as usize, &[ValType::F32; 2], Some(ValType::F32)),
                    op => unreachable!("{op:?} of {ty:?}"),
                });
            }
            _ => self.c.f.op(match (op, is_long) {
                (ArithOp::Add, false) => Op::I32Add,
                (ArithOp::Sub, false) => Op::I32Sub,
                (ArithOp::Mul, false) => Op::I32Mul,
                (ArithOp::Div, false) => Op::I32DivS,
                (ArithOp::Rem, false) => Op::I32RemS,
                (ArithOp::And, false) => Op::I32And,
                (ArithOp::Or, false) => Op::I32Or,
                (ArithOp::Xor, false) => Op::I32Xor,
                (ArithOp::Add, true) => Op::I64Add,
                (ArithOp::Sub, true) => Op::I64Sub,
                (ArithOp::Mul, true) => Op::I64Mul,
                (ArithOp::Div, true) => Op::I64DivS,
                (ArithOp::Rem, true) => Op::I64RemS,
                (ArithOp::And, true) => Op::I64And,
                (ArithOp::Or, true) => Op::I64Or,
                (ArithOp::Xor, true) => Op::I64Xor,
            }),
        }
    }

    fn convert(&mut self, op: Conversion) {
        use Conversion::*;
        let op = match op {
            I2l => Op::I64ExtendI32S,
            I2f => Op::F32ConvertI32S,
            I2d => Op::F64ConvertI32S,
            L2i => Op::I32WrapI64,
            L2f => Op::F32ConvertI64S,
            L2d => Op::F64ConvertI64S,
            F2i => return self.c.f.truncate(Truncate::I32F32),
            F2l => return self.c.f.truncate(Truncate::I64F32),
            D2i => return self.c.f.truncate(Truncate::I32F64),
            D2l => return self.c.f.truncate(Truncate::I64F64),
            F2d => Op::F64PromoteF32,
            D2f => Op::F32DemoteF64,
            I2b => Op::I32Extend8S,
            I2s => Op::I32Extend16S,
            I2c => { self.c.f.i32(0xffff); Op::I32And }
            FloatToBits => Op::I32ReinterpretF32,
            BitsToFloat => Op::F32ReinterpretI32,
            DoubleToBits => Op::I64ReinterpretF64,
            BitsToDouble => Op::F64ReinterpretI64,
        };
        self.c.f.op(op);
    }

    // Memory. The address is on the stack.




    fn load_static(&mut self, v: Value, address: usize, volatile: bool) {
        self.c.f.address(address);
        if volatile { self.c.f.atomic(Atomic::I64Load, 0) } else { self.c.f.access(Access::I64Load, 0) }
        from_bits(&mut self.c.f, self.ir.instr(v).ty);
        self.set(v);
    }


    /// Leaves an address on the stack, and gives the offset from there to the element.
    fn element(&mut self, array: Value, index: Value, elem: ElemType, needs_null_check: bool, needs_range_check: bool, info: &Info<'a>) -> u32 {
        if needs_null_check { self.null_check(array, info); }
        if needs_range_check {
            self.get(index);
            self.get(array);
            self.c.f.access(Access::I32Load, ARRAY_LENGTH);
            self.c.f.op(Op::I32GeU);
            self.leave_if(VmCall::ThrowRangeCheck, [Argument::Value(index), Argument::Value(array)], info);
        }
        self.get(array);
        let (scale, base) = (elem.log2_size() as u32, elem.base_offset() as u32);
        if let Some(offset) = self.constant(index).and_then(|i| i32::try_from((i << scale) + base as i64).ok()).filter(|&o| o >= 0) { return offset as u32; }
        self.get(index);
        if scale != 0 { self.c.f.i32(scale as i32); self.c.f.op(Op::I32Shl); }
        self.c.f.op(Op::I32Add);
        base
    }

    /// Of what Unsafe accesses: with null for the object it is any address.
    fn unsafe_address(&mut self, obj: Value, offset: Value) -> u32 {
        self.get(obj);
        if let Some(offset) = self.constant(offset).and_then(|o| u32::try_from(o).ok()) { return offset; }
        self.get(offset);
        self.c.f.ops(&[Op::I32WrapI64, Op::I32Add]);
        0
    }

    // Objects.





}

fn comparison(cond: Cond, is_long: bool, unsigned: bool) -> Op {
    match (cond, is_long, unsigned) {
        (Cond::Eq, false, _) => Op::I32Eq,
        (Cond::Ne, false, _) => Op::I32Ne,
        (Cond::Lt, false, false) => Op::I32LtS,
        (Cond::Ge, false, false) => Op::I32GeS,
        (Cond::Gt, false, false) => Op::I32GtS,
        (Cond::Le, false, false) => Op::I32LeS,
        (Cond::Lt, false, true) => Op::I32LtU,
        (Cond::Ge, false, true) => Op::I32GeU,
        (Cond::Gt, false, true) => Op::I32GtU,
        (Cond::Le, false, true) => Op::I32LeU,
        (Cond::Eq, true, _) => Op::I64Eq,
        (Cond::Ne, true, _) => Op::I64Ne,
        (Cond::Lt, true, false) => Op::I64LtS,
        (Cond::Ge, true, false) => Op::I64GeS,
        (Cond::Gt, true, false) => Op::I64GtS,
        (Cond::Le, true, false) => Op::I64LeS,
        (Cond::Lt, true, true) => Op::I64LtU,
        (Cond::Ge, true, true) => Op::I64GeU,
        (Cond::Gt, true, true) => Op::I64GtU,
        (Cond::Le, true, true) => Op::I64LeU,
    }
}
