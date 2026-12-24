//! From HIR to LIR for x86-64 (c1_LIRGenerator, c1_LIRGenerator_x86).

use super::block_order::BlockOrder;
use super::ir::*;
use super::lir::*;
use crate::compiler::runtime::call_linking::LINK_TO_MEMBER;
use crate::compiler::runtime::macro_assembler::ARRAY_LENGTH_OFFSET;
use crate::compiler::asm::x86_64::{Reg, Xmm};
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::ci::signature::BasicType;
use crate::compiler::code::nmethod::Resume;
use crate::compiler::runtime::fmod::{drem, frem};
use crate::compiler::runtime::adapters::{java_calling_convention, ArgLocation};
use crate::compiler::runtime::vm_calls::ARGUMENTS;
use crate::runtime::types::{ElemType, Slot};

pub(crate) struct LirGenerator<'a> {
    ir: &'a Ir,
    params: &'a [ArgLocation],
    used: Vec<bool>,
    /// By value: its virtual register.
    registers: Vec<Option<Opr>>,
    lir: Lir,
    ops: Vec<LirOp>,
}

/// Where a call has its result.
fn result_register(ty: BasicType) -> Opr { if is_float(ty) { Opr::Fpu(Xmm(0)) } else { Opr::Cpu(Reg::Rax) } }

fn location(place: ArgLocation, on_stack: fn(u32) -> Opr) -> Opr {
    match place {
        ArgLocation::Int(r) => Opr::Cpu(r),
        ArgLocation::Float(x) => Opr::Fpu(x),
        ArgLocation::Stack(n) => on_stack(n as u32),
    }
}

impl<'a> LirGenerator<'a> {
    pub(crate) fn generate(ir: &'a Ir, order: &BlockOrder, params: &'a [ArgLocation]) -> Lir {
        let mut g = LirGenerator {
            ir,
            params,
            used: ir.used_values(),
            registers: vec![None; ir.instrs.len()],
            lir: Lir { blocks: vec![vec![]; ir.blocks.len()], virtuals: vec![] },
            ops: vec![],
        };
        for &b in &order.order {
            let phis = if ir.block(b).exception_states.is_empty() { vec![] } else { g.used_phis(b) };
            let phis = phis.into_iter().map(|p| g.operand(p)).collect();
            g.emit(LirOp::Label(b, phis));
            for &v in &ir.block(b).instrs { if g.used[v.idx()] { g.value(v); } }
            g.end(b);
            g.lir.blocks[b.idx()] = std::mem::take(&mut g.ops);
        }
        g.lir
    }

    fn emit(&mut self, op: LirOp) { self.ops.push(op); }
    fn new_register(&mut self, ty: BasicType) -> Opr {
        self.lir.virtuals.push(ty);
        Opr::Virtual(self.lir.virtuals.len() as u32 - 1)
    }
    fn mov(&mut self, ty: BasicType, src: Opr, dst: Opr) { self.emit(LirOp::Move { ty, src, dst }); }
    fn copy(&mut self, ty: BasicType, src: Opr) -> Opr {
        let r = self.new_register(ty);
        self.mov(ty, src, r);
        r
    }

    fn used_phis(&self, b: BlockId) -> Vec<Value> {
        self.ir.block(b).phis.iter().copied().filter(|p| self.used[p.idx()]).collect()
    }

    /// LIRGenerator::state_for. `after`: how to go on behind the bytecode, if that is what
    /// the state is for.
    fn info(&mut self, scope: ScopeId, bci: usize, edges: &[ExceptionEdge], state: Option<StateId>, after: Resume) -> Info {
        let handlers = edges.iter().map(|e| HandlerEntry {
            block: e.handler,
            depth: e.depth,
            bci: e.handler_bci,
            phis: self.used_phis(e.handler).into_iter().map(|phi| {
                let value = self.ir.exception_phi_operand(phi, e.state);
                (self.ir.instr(phi).ty, self.operand(value), self.operand(phi))
            }).collect(),
            moves: vec![],
        }).collect();
        let ir = self.ir;
        let states = ir.nested_states(state).map(|DeoptState { state, kind, .. }| {
            let mut operand = |v: Value| (self.ir.instr(v).ty, self.operand(v));
            StateValues {
                locals: state.locals.iter().map(|v| v.map(&mut operand)).collect(),
                stack: state.stack.iter().map(|&v| operand(v)).collect(),
                resume: match kind {
                    StateKind::Before => Resume::Reexecute,
                    StateKind::After => after,
                    StateKind::Exception => Resume::Throw,
                    StateKind::Call => Resume::Call,
                },
            }
        }).collect();
        Info { positions: ir.positions(scope, bci).collect(), locks: ir.locks(scope).collect(), oops: vec![], handlers, states, deoptimizes: false }
    }

    /// That of the synchronized method which the instruction is in.
    fn lock_of(&self, v: Value) -> usize { self.ir.locks(self.ir.instr(v).scope).next().flatten().expect("a synchronized method") }

    /// The register of a value, or its constant.
    fn operand(&mut self, v: Value) -> Opr {
        if let Node::Const(c) = self.ir.instr(v).node { return Opr::Const(c); }
        if let Some(r) = self.registers[v.idx()] { return r; }
        let r = self.new_register(self.ir.instr(v).ty);
        self.registers[v.idx()] = Some(r);
        r
    }
    fn in_register(&mut self, v: Value) -> Opr {
        match self.operand(v) {
            c @ Opr::Const(_) => self.copy(self.ir.instr(v).ty, c),
            r => r,
        }
    }
    /// A register, or a constant that an instruction can hold or address.
    fn register_or_constant(&mut self, v: Value) -> Opr {
        match self.operand(v) {
            Opr::Const(c) if !is_float(c.ty()) && c.as_immediate().is_none() => self.in_register(v),
            o => o,
        }
    }

    fn value(&mut self, v: Value) {
        let Instr { ty, ref node, scope, bci, ref handlers, state, needs_null_check, needs_range_check, deoptimizes, .. } = *self.ir.instr(v);
        let after = match node {
            Node::RegisterFinalizer(_) => Resume::Return,
            _ => Resume::After { result: ty, in_vm_result: !matches!(node, Node::Invoke { .. } | Node::ArrayCopy { .. }) },
        };
        let info = Info { deoptimizes, ..self.info(scope, bci, handlers, state, after) };
        let null_check = needs_null_check.then_some(&info);
        let range_check = needs_range_check.then_some(&info);
        match *node {
            Node::Const(_) | Node::Phi { .. } => {}
            Node::Param(i) => {
                let place = location(self.params[i], Opr::Arg);
                let dst = self.operand(v);
                self.mov(ty, place, dst);
            }
            Node::Negate(x) => {
                let (x, dst) = (self.operand(x), self.operand(v));
                self.mov(ty, x, dst);
                self.emit(LirOp::Negate { ty, dst });
            }
            Node::Shift { op, x, count } => {
                let mut count = self.operand(count);
                if count.is_register() {
                    self.mov(BasicType::Int, count, Opr::Cpu(Reg::Rcx));
                    count = Opr::Cpu(Reg::Rcx);
                }
                let (x, dst) = (self.operand(x), self.operand(v));
                self.mov(ty, x, dst);
                self.emit(LirOp::Shift { op, ty, count, dst });
            }
            Node::Convert { op, x } => {
                let (src, dst) = (self.in_register(x), self.operand(v));
                self.emit(LirOp::Convert { op, src, dst });
            }
            Node::Sqrt(x) => {
                let (src, dst) = (self.in_register(x), self.operand(v));
                self.emit(LirOp::Sqrt { src, dst });
            }
            Node::CallLeaf { function, ref args } => self.call_leaf(ty, function, args, v),
            Node::Compare { op, x, y } => {
                let operand_type = self.ir.instr(x).ty;
                let (x, y, dst) = (self.in_register(x), self.register_or_constant(y), self.operand(v));
                self.emit(LirOp::Compare { op, ty: operand_type, x, y, dst });
            }
            Node::IfOp { cond, x, y, then, otherwise } => {
                let dst = self.operand(v);
                let (then, otherwise) = (self.operand(then), self.in_register(otherwise));
                self.mov(ty, then, dst);
                let operand_type = self.ir.instr(x).ty;
                let (x, y) = (self.in_register(x), self.register_or_constant(y));
                self.emit(LirOp::Cmp { ty: operand_type, x, y });
                self.emit(LirOp::CondMove { cond: cond.negate(), ty, src: otherwise, dst });
            }
            Node::RangeCheckPredicate { cond, unsigned, x, y } => {
                let (x, y) = (self.in_register(x), self.register_or_constant(y));
                self.emit(LirOp::Predicate { cond, unsigned, x, y, info });
            }
            Node::Arith { op, x, y } => self.arith(ty, op, x, y, v, info),
            Node::LoadConstant { address } | Node::LoadStatic { address, .. } => {
                let dst = self.operand(v);
                self.emit(LirOp::LoadAbsolute { ty, address, dst });
            }
            Node::LoadField { obj, field, .. } => {
                let base = self.not_null(obj, null_check);
                let dst = self.operand(v);
                self.emit(LirOp::Load { elem: field.ty(), src: Address { base, index: None, disp: field.offset() as i32 }, dst });
            }
            Node::StoreField { obj, field, value, volatile } => {
                let base = self.in_register(obj);
                let src = self.value_to_store(value, field.ty());
                if let Some(info) = null_check { self.emit(LirOp::NullCheck { obj: base, info: info.clone() }); }
                self.store(field.ty(), src, Address { base, index: None, disp: field.offset() as i32 });
                if volatile { self.emit(LirOp::StoreLoadBarrier); }
            }
            Node::StoreStatic { address, value, volatile, modified_oops } => {
                let (ty, src) = (self.ir.instr(value).ty, self.immediate_or_register(value));
                self.emit(LirOp::StoreAbsolute { ty, src, address });
                if let Some(address) = modified_oops { self.emit(LirOp::SetFlag { address }); }
                if volatile { self.emit(LirOp::StoreLoadBarrier); }
            }
            Node::ArrayLength(x) => {
                let base = self.not_null(x, null_check);
                let dst = self.operand(v);
                self.emit(LirOp::Load { elem: ElemType::Int, src: Address { base, index: None, disp: ARRAY_LENGTH_OFFSET }, dst });
            }
            Node::LoadIndexed { array, index, elem } => {
                let base = self.not_null(array, null_check);
                let src = self.element(base, index, elem, range_check);
                let dst = self.operand(v);
                self.emit(LirOp::Load { elem, src, dst });
            }
            Node::StoreIndexed { array, index, elem, value } => {
                let base = self.not_null(array, null_check);
                let dst = self.element(base, index, elem, range_check);
                let mut src = self.immediate_or_register(value);
                if elem == ElemType::Ref && src.is_register() {
                    let temps = [self.new_register(BasicType::Long), self.new_register(BasicType::Long)];
                    self.emit(LirOp::StoreCheck { value: src, array: base, temps, info: info.clone() });
                }
                if elem == ElemType::Byte && src.is_register() {
                    src = self.copy(BasicType::Int, src);
                    self.emit(LirOp::MaskBoolean { array: base, dst: src });
                } else if let (ElemType::Byte, Opr::Const(Const::Int(n))) = (elem, src) {
                    // 0 and 1 are the same as booleans and as bytes.
                    if n & 1 != n {
                        src = self.copy(BasicType::Int, src);
                        self.emit(LirOp::MaskBoolean { array: base, dst: src });
                    }
                }
                self.store(elem, src, dst);
            }
            Node::NewInstance(klass) => {
                let dst = self.operand(v);
                self.emit(LirOp::AllocateObject { klass, dst, info: info.clone() });
            }
            Node::NewArray { klass, length } => {
                let (length, dst) = (self.in_register(length), self.operand(v));
                self.emit(LirOp::AllocateArray { klass, length, dst, info: info.clone() });
            }
            Node::CheckCast { obj, klass } => {
                let (obj, temp, dst) = (self.in_register(obj), self.new_register(BasicType::Long), self.operand(v));
                self.emit(LirOp::CheckCast { obj, klass, temp, info: info.clone() });
                self.mov(ty, obj, dst);
            }
            Node::CheckReceiver { obj, klass } => {
                let (obj, temp) = (self.in_register(obj), self.new_register(BasicType::Long));
                self.emit(LirOp::CheckCast { obj, klass, temp, info: Info { deoptimizes: true, ..info } });
            }
            Node::InstanceOf { obj, klass } => {
                let (obj, temp, dst) = (self.in_register(obj), self.new_register(BasicType::Long), self.operand(v));
                self.emit(LirOp::InstanceOf { obj, klass, temp, dst, info: info.clone() });
            }
            Node::IsInstance { klass, obj } => {
                let (klass, obj) = (self.in_register(klass), self.in_register(obj));
                let (temp, dst) = (self.new_register(BasicType::Long), self.operand(v));
                self.emit(LirOp::IsInstance { klass, obj, temp, dst, info: info.clone() });
            }
            Node::NewMultiArray { klass, ref lengths } => {
                for (i, &length) in lengths.iter().enumerate() {
                    let length = self.operand(length);
                    self.mov(BasicType::Int, length, Opr::Out((ARGUMENTS + i) as u32));
                }
                let dst = self.operand(v);
                self.emit(LirOp::AllocateMultiArray { klass, rank: lengths.len(), dst, info });
            }
            Node::Invoke { target, has_receiver, ref args } => {
                if has_receiver { self.not_null(args[0], null_check); }
                let mut args = &args[..];
                let mut member = None;
                if target == CallTarget::Adapter {
                    let (&last, others) = args.split_last().expect("a call site");
                    (args, member) = (others, Some((BasicType::Long, self.operand(last), Opr::Cpu(LINK_TO_MEMBER))));
                }
                if let CallTarget::LinkTo { linker, .. } = target {
                    if linker != Linker::Static { self.not_null(args[0], null_check); }
                    let (&last, others) = args.split_last().expect("a MemberName");
                    (args, member) = (others, Some((BasicType::Object, self.operand(last), Opr::Cpu(LINK_TO_MEMBER))));
                }
                let types: Vec<_> = args.iter().map(|&a| self.ir.instr(a).ty).collect();
                let (places, _) = java_calling_convention(&types);
                let mut args: Vec<_> = args.iter().zip(types).zip(places).map(|((&a, ty), place)| (ty, self.operand(a), location(place, Opr::Out))).chain(member).collect();
                // Those in registers last, to keep the registers for a short time.
                args.sort_by_key(|a| !a.2.is_stack());
                for &(ty, value, place) in &args { self.mov(ty, value, place); }
                let result = (ty != BasicType::Void).then(|| result_register(ty));
                let args = args.into_iter().map(|a| a.2).filter(|place| place.is_register()).collect();
                self.emit(LirOp::Call { target, args, result, info });
                if let Some(r) = result.filter(|_| self.used[v.idx()]) {
                    let dst = self.operand(v);
                    self.mov(ty, r, dst);
                }
            }
            Node::MonitorEnter(x) => {
                let (obj, temps) = (self.not_null(x, null_check), [Opr::Cpu(Reg::Rax), self.new_register(BasicType::Long)]);
                self.emit(LirOp::MonitorEnter { obj, temps, info });
            }
            Node::MonitorExit(x) => {
                let (obj, temps) = (self.not_null(x, null_check), [Opr::Cpu(Reg::Rax), self.new_register(BasicType::Long)]);
                self.emit(LirOp::MonitorExit { obj, temps, info });
            }
            Node::GetClass(x) => {
                let (obj, dst) = (self.not_null(x, null_check), self.operand(v));
                self.emit(LirOp::LoadMirror { obj, dst, info });
            }
            Node::LinkCallSite { class, index } => {
                let dst = self.operand(v);
                self.emit(LirOp::LinkCallSite { class, index, dst, info });
            }
            Node::Appendix(x) => {
                let (site, dst) = (self.in_register(x), self.operand(v));
                self.emit(LirOp::LoadAppendix { site, dst });
            }
            Node::RegisterFinalizer(x) => {
                let (obj, temp) = (self.in_register(x), self.new_register(BasicType::Long));
                self.emit(LirOp::RegisterFinalizer { obj, temp, info });
            }
            Node::CurrentThread => {
                let dst = self.operand(v);
                self.emit(LirOp::LoadCurrentThread { dst });
            }
            Node::ArrayCopy { method, ref args } => {
                let types: Vec<_> = args.iter().map(|&a| self.ir.instr(a).ty).collect();
                let places: Vec<_> = java_calling_convention(&types).0.into_iter().map(|place| location(place, Opr::Out)).collect();
                for ((&arg, ty), &place) in args.iter().zip(types).zip(&places) {
                    let value = self.operand(arg);
                    self.mov(ty, value, place);
                }
                self.emit(LirOp::ArrayCopy { method, args: places, info });
            }
            Node::UnsafeGet { obj, offset, elem, .. } => {
                let (src, dst) = (self.unsafe_address(obj, offset), self.operand(v));
                self.emit(LirOp::Load { elem, src, dst });
            }
            Node::UnsafePut { obj, offset, elem, value, volatile } => {
                let (dst, src) = (self.unsafe_address(obj, offset), self.value_to_store(value, elem));
                self.store(elem, src, dst);
                if volatile { self.emit(LirOp::StoreLoadBarrier); }
            }
            Node::CompareAndSet { obj, offset, elem, expected, new } => {
                let (at, new) = (self.unsafe_address(obj, offset), self.in_register(new));
                let (expected, dst) = (self.operand(expected), self.operand(v));
                self.mov(BasicType::of_element(elem), expected, Opr::Cpu(Reg::Rax));
                self.emit(LirOp::CompareAndSwap { elem, at, new, dst });
                if elem == ElemType::Ref { self.emit(LirOp::CardMark(at)); }
            }
            Node::GetAndUpdate { obj, offset, elem, update, value } => {
                let (at, value, dst) = (self.unsafe_address(obj, offset), self.operand(value), self.operand(v));
                self.mov(ty, value, dst);
                self.emit(LirOp::Exchange { elem, update, at, value: dst });
                if elem == ElemType::Ref { self.emit(LirOp::CardMark(at)); }
            }
            Node::NotStaticField { obj, offset, class } => {
                let (obj, offset) = (self.in_register(obj), self.in_register(offset));
                self.emit(LirOp::NotStaticField { obj, offset, class, info });
            }
            Node::Fence { full } => if full { self.emit(LirOp::StoreLoadBarrier); },
            Node::SetLockedObject(x) => {
                let obj = self.in_register(x);
                self.emit(LirOp::SetLockedObject { lock: self.lock_of(v), obj });
            }
            Node::LockedObject => {
                let dst = self.operand(v);
                self.emit(LirOp::LoadLockedObject { lock: self.lock_of(v), dst });
            }
            Node::OsrLocal { buffer, index } => {
                let (base, dst) = (self.in_register(buffer), self.operand(v));
                let src = Address { base, index: None, disp: (index * std::mem::size_of::<Slot>()) as i32 };
                self.emit(LirOp::LoadSlot { ty, src, dst });
            }
            Node::NullCheck(x) => { self.not_null(x, null_check); }
            Node::ProfileCount { address } => self.emit(LirOp::ProfileCount { address }),
            Node::ProfileType { obj, profile, is_type_check } => {
                let (obj, temp) = (self.in_register(obj), self.new_register(BasicType::Long));
                self.emit(LirOp::ProfileType { obj, cells: profile, is_type_check, temp });
            }
            Node::CountEvent { method, bci, counter, mask } => self.emit(LirOp::CountEvent { method, bci, counter, mask, info }),
            Node::NullAssert(x) => {
                let obj = self.in_register(x);
                self.emit(LirOp::NullAssert { obj, info });
            }
            Node::ExceptionObject => {
                let dst = self.operand(v);
                self.emit(LirOp::LoadException { dst });
            }
        }
    }

    /// A reference in a register, once it is known not to be null. `check`: if it may be.
    fn not_null(&mut self, v: Value, check: Option<&Info>) -> Opr {
        let obj = self.in_register(v);
        if let Some(info) = check { self.emit(LirOp::NullCheck { obj, info: info.clone() }); }
        obj
    }

    /// The address of an array element, once the index is known to be valid. `check`: if it
    /// may not be.
    fn element(&mut self, array: Opr, index: Value, elem: ElemType, check: Option<&Info>) -> Address {
        let index = self.register_or_constant(index);
        if let Some(info) = check { self.emit(LirOp::RangeCheck { index, array, info: info.clone() }); }
        let scale = elem.log2_size() as u8;
        if let Opr::Const(c) = index {
            let i = c.as_integer().expect("an int");
            if let Ok(disp) = i32::try_from(elem.base_offset() as i64 + (i << scale)) {
                return Address { base: array, index: None, disp };
            }
        }
        let index = if index.is_register() { index } else { self.copy(BasicType::Int, index) };
        Address { base: array, index: Some((index, scale)), disp: elem.base_offset() as i32 }
    }

    /// Of what Unsafe accesses: with null for the object it is any address.
    fn unsafe_address(&mut self, obj: Value, offset: Value) -> Address {
        let base = self.in_register(obj);
        match self.operand(offset) {
            Opr::Const(c) if c.as_immediate().is_some() => Address { base, index: None, disp: c.as_immediate().expect("checked") },
            _ => Address { base, index: Some((self.in_register(offset), 0)), disp: 0 },
        }
    }

    /// A register, or a constant that a store can hold.
    fn immediate_or_register(&mut self, v: Value) -> Opr {
        match self.operand(v) {
            Opr::Const(c) if c.as_immediate().is_none() => self.in_register(v),
            o => o,
        }
    }

    /// The value for a field of type `elem`.
    fn value_to_store(&mut self, v: Value, elem: ElemType) -> Opr {
        let value = self.immediate_or_register(v);
        if elem != ElemType::Boolean { return value; }
        if let Opr::Const(Const::Int(n)) = value { return Opr::Const(Const::Int(n & 1)); }
        let masked = self.copy(BasicType::Int, value);
        self.emit(LirOp::Binary { op: BinOp::And, ty: BasicType::Int, src: Opr::Const(Const::Int(1)), dst: masked });
        masked
    }

    /// Store with the collector's barrier.
    fn store(&mut self, elem: ElemType, src: Opr, dst: Address) {
        self.emit(LirOp::Store { elem, src, dst });
        if elem == ElemType::Ref { self.emit(LirOp::CardMark(dst)); }
    }

    fn call_leaf(&mut self, ty: BasicType, function: usize, args: &[Value], v: Value) {
        for (i, &arg) in args.iter().enumerate() {
            let src = self.operand(arg);
            self.mov(self.ir.instr(arg).ty, src, Opr::Fpu(Xmm(i as u8)));
        }
        let (result, dst) = (result_register(ty), self.operand(v));
        self.emit(LirOp::CallLeaf { function, args: args.len(), result });
        self.mov(ty, result, dst);
    }

    fn arith(&mut self, ty: BasicType, op: ArithOp, x: Value, y: Value, v: Value, info: Info) {
        let op = match op {
            ArithOp::Add => BinOp::Add,
            ArithOp::Sub => BinOp::Sub,
            ArithOp::Mul => BinOp::Mul,
            ArithOp::And => BinOp::And,
            ArithOp::Or => BinOp::Or,
            ArithOp::Xor => BinOp::Xor,
            ArithOp::Div if is_float(ty) => BinOp::Div,
            ArithOp::Rem if is_float(ty) => {
                return self.call_leaf(ty, if ty == BasicType::Float { frem() } else { drem() }, &[x, y], v);
            }
            ArithOp::Div | ArithOp::Rem => return self.divide(ty, op == ArithOp::Rem, x, y, v, info),
        };
        let (x, y, dst) = (self.operand(x), self.register_or_constant(y), self.operand(v));
        self.mov(ty, x, dst);
        // strength_reduce_multiply
        if let (BinOp::Mul, Opr::Const(c)) = (op, y) {
            if let Some(n) = c.as_integer().filter(|n| *n > 0 && n & (n - 1) == 0) {
                let count = Opr::Const(Const::Int(n.trailing_zeros() as i32));
                return self.emit(LirOp::Shift { op: ShiftOp::Shl, ty, count, dst });
            }
        }
        self.emit(LirOp::Binary { op, ty, src: y, dst });
    }

    fn divide(&mut self, ty: BasicType, remainder: bool, x: Value, y: Value, v: Value, info: Info) {
        let divisor = match self.operand(y) {
            Opr::Const(c) if c.as_integer() != Some(0) => c.as_integer().expect("an integer division"),
            _ => {
                let divisor = self.in_register(y);
                self.emit(LirOp::ZeroCheck { ty, divisor, info });
                let (x, dst) = (self.operand(x), self.operand(v));
                return self.divide_by_register(ty, remainder, x, divisor, dst, true);
            }
        };
        let (x, dst) = (self.register_or_constant(x), self.operand(v));
        let integer = |n: i64| Opr::Const(if ty == BasicType::Int { Const::Int(n as i32) } else { Const::Long(n) });
        let count = |n: u32| Opr::Const(Const::Int(n as i32));
        if divisor == 1 || divisor == -1 {
            if remainder { return self.mov(ty, integer(0), dst); }
            self.mov(ty, x, dst);
            if divisor == -1 { self.emit(LirOp::Negate { ty, dst }); }
            return;
        }
        if divisor > 0 && divisor & (divisor - 1) == 0 && i32::try_from(divisor).is_ok() {
            // Shifting rounds down: add divisor - 1 to a negative dividend first.
            let log = divisor.trailing_zeros();
            let bits = if ty == BasicType::Int { 32 } else { 64 };
            let rounded = self.copy(ty, x);
            self.emit(LirOp::Shift { op: ShiftOp::Shr, ty, count: count(bits - 1), dst: rounded });
            self.emit(LirOp::Shift { op: ShiftOp::Ushr, ty, count: count(bits - log), dst: rounded });
            self.emit(LirOp::Binary { op: BinOp::Add, ty, src: x, dst: rounded });
            if remainder {
                self.emit(LirOp::Binary { op: BinOp::And, ty, src: integer(-divisor), dst: rounded });
                self.mov(ty, x, dst);
                self.emit(LirOp::Binary { op: BinOp::Sub, ty, src: rounded, dst });
            } else {
                self.emit(LirOp::Shift { op: ShiftOp::Shr, ty, count: count(log), dst: rounded });
                self.mov(ty, rounded, dst);
            }
            return;
        }
        let divisor = self.copy(ty, integer(divisor));
        self.divide_by_register(ty, remainder, x, divisor, dst, false);
    }

    fn divide_by_register(&mut self, ty: BasicType, remainder: bool, x: Opr, divisor: Opr, dst: Opr, can_overflow: bool) {
        let result = Opr::Cpu(if remainder { Reg::Rdx } else { Reg::Rax });
        self.mov(ty, x, Opr::Cpu(Reg::Rax));
        self.emit(LirOp::Divide { ty, divisor, dst: result, can_overflow });
        self.mov(ty, result, dst);
    }

    fn end(&mut self, b: BlockId) {
        let block = self.ir.block(b);
        let info = self.info(block.end_scope, block.end_bci, &block.end_handlers, block.end_state, Resume::Reexecute);
        if block.polls { self.emit(LirOp::Safepoint(info.clone())); }
        match block.end {
            End::Goto(to) => {
                self.move_to_phis(b, to);
                self.emit(LirOp::Jump(to));
            }
            End::If { cond, x, y, unordered, then, otherwise, profile } => {
                let ty = self.ir.instr(x).ty;
                let (x, y) = (self.in_register(x), self.register_or_constant(y));
                self.emit(LirOp::Cmp { ty, x, y });
                let float = is_float(ty);
                if let Some((taken, not_taken)) = profile {
                    let (unordered, temp) = (float.then_some(if unordered { taken } else { not_taken }), self.new_register(BasicType::Long));
                    self.emit(LirOp::ProfileBranch { cond, float, taken, not_taken, unordered, temp });
                }
                let unordered = float.then_some(if unordered { then } else { otherwise });
                self.emit(LirOp::Branch { cond, float, unordered, to: then });
                self.emit(LirOp::Jump(otherwise));
            }
            End::Switch { tag, ref cases, default, profile } => {
                let x = self.in_register(tag);
                if let Some(cells) = profile {
                    let temp = self.new_register(BasicType::Long);
                    self.emit(LirOp::ProfileSwitch { tag: x, keys: cases.iter().map(|c| c.0).collect(), cells, temp });
                }
                let ty = BasicType::Int;
                let int = |v: i32| Opr::Const(Const::Int(v));
                // do_SwitchRanges. The ranges ascend, so what is below one and in
                // none before it goes to the default.
                for (low, high, to) in switch_ranges(cases, default) {
                    self.emit(LirOp::Cmp { ty, x, y: int(low) });
                    if low != high {
                        self.emit(LirOp::Branch { cond: Cond::Lt, float: false, unordered: None, to: default });
                        self.emit(LirOp::Cmp { ty, x, y: int(high) });
                    }
                    let cond = if low == high { Cond::Eq } else { Cond::Le };
                    self.emit(LirOp::Branch { cond, float: false, unordered: None, to });
                }
                self.emit(LirOp::Jump(default));
            }
            End::Throw(v) => {
                let exception = self.in_register(v);
                self.emit(LirOp::Throw { exception, info });
            }
            End::Deoptimize => self.emit(LirOp::Deoptimize(info)),
            End::Return(None) => self.emit(LirOp::Return { value: None }),
            End::Return(Some(v)) => {
                let ty = self.ir.instr(v).ty;
                let result = result_register(ty);
                let v = self.operand(v);
                self.mov(ty, v, result);
                self.emit(LirOp::Return { value: Some(result) });
            }
        }
    }

    /// LIRGenerator::move_to_phi: give the phis of `to` their values for the edge
    /// from `from`.
    fn move_to_phis(&mut self, from: BlockId, to: BlockId) {
        let mut moves = vec![];
        for &phi in &self.ir.block(to).phis {
            if !self.used[phi.idx()] { continue; }
            let v = self.ir.phi_operand(phi, from);
            moves.push((self.ir.instr(phi).ty, self.operand(v), self.operand(phi)));
        }
        let virtuals = &mut self.lir.virtuals;
        let ops = sequentialize(moves, |ty| {
            virtuals.push(ty);
            Opr::Virtual(virtuals.len() as u32 - 1)
        });
        self.ops.extend(ops);
    }
}

/// LIRGenerator::create_lookup_ranges: neighbouring keys with the same target,
/// without those of the default.
fn switch_ranges(cases: &[(i32, BlockId)], default: BlockId) -> Vec<(i32, i32, BlockId)> {
    let mut ranges: Vec<(i32, i32, BlockId)> = vec![];
    for &(key, to) in cases {
        if to == default { continue; }
        match ranges.last_mut() {
            Some((_, high, t)) if *t == to && high.checked_add(1) == Some(key) => *high = key,
            _ => ranges.push((key, key, to)),
        }
    }
    ranges
}
