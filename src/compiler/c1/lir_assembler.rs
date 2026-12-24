//! From LIR to x86-64 code (c1_LIRAssembler, c1_LIRAssembler_x86).

use crate::compiler::method_data::{row_cells, NULL_SEEN_CELL, TYPE_PROFILE_WIDTH};
use crate::compiler::policy::InvocationCounter;
use super::ir::{is_float, BlockId, CompareOp, Cond, Const, Conversion, ShiftOp};
use crate::compiler::ci::intrinsics::Update;
use super::lir::*;
use crate::class_loader::class_file::{CallSiteLink, ClassFile, ResolvedCallSite, STATIC_FIELD_OFFSET_BASE};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::x86_64::*;
use crate::compiler::ci::{call_site::CallTarget, signature::BasicType};
use crate::compiler::code::nmethod::{CompiledCode, DebugInfo, FrameState, ValueSource};
use crate::compiler::runtime::stubs::{INT_ARGS, THREAD};
use crate::compiler::runtime::call_linking::CallAssembler;
use crate::compiler::runtime::macro_assembler::{ARRAY_LENGTH_OFFSET, KLASS_OFFSET, THREAD_OBJECT_OFFSET};
use crate::compiler::runtime::stubs::{saved_float_register_offset, saved_register_offset, RESULT};
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall, ARGUMENTS};
use crate::compiler::runtime::Environment;
use crate::runtime::arraycopy::generic_arraycopy;
use crate::runtime::compressed_oops;
use crate::runtime::types::ElemType;
use std::mem::offset_of;
use std::ops::Range;

pub(crate) struct LirAssembler<'a> {
    a: Assembler,
    env: &'a Environment,
    labels: Vec<Label>,
    /// Without the return address and the saved rbp.
    frame_size: i32,
    /// Bytes at the bottom of the frame for the arguments of calls.
    arguments: i32,
    /// The first of the slots with the objects that synchronized methods lock.
    first_lock: u32,
    slow_paths: Vec<SlowPath>,
    debug_info: Vec<DebugInfo>,
    calls: CallAssembler,
    /// By call: the handlers that its exceptions can go to. They get an address once
    /// all blocks have one.
    handlers: Vec<Vec<HandlerEntry>>,
    /// The polls, and the code for a safepoint.
    faults: Vec<(Range<usize>, Label)>,
}

/// Code for rare cases, after the rest (CodeStub).
enum SlowPath {
    /// Without `back` the call doesn't return.
    Vm { entry: Label, back: Option<Label>, call: VmCall, arguments: Vec<Argument>, result: Option<Reg>, info: Info },
    /// Call the method, with the arguments that were saved in the frame.
    ArrayCopy { entry: Label, back: Label, method: *const MethodInfo, args: usize, info: Info },
    /// The value of a conversion to an integer that doesn't fit.
    Saturate { entry: Label, back: Label, double: bool, w: bool, src: Xmm, dst: Reg },
}

/// Of a call to the VM.
enum Argument { Opr(Opr), Klass(*const ClassFile), Method(*const MethodInfo), Count(usize) }

/// `method`: None for on-stack replacement.
pub(crate) fn assemble(method: Option<&MethodInfo>, lir: &Lir, code: &[BlockId], mut slots: u32, lock_count: usize, env: &Environment) -> CompiledCode {
    let mut a = Assembler::default();
    let calls = CallAssembler::new(&mut a, method);
    let labels = lir.blocks.iter().map(|_| a.new_label()).collect();
    let first_lock = slots;
    slots += lock_count as u32;
    let ops = || code.iter().flat_map(|b| &lir.blocks[b.idx()]);
    // Only a frame that calls something can be deoptimized.
    let has_calls = ops().any(|op| op.clone().info_mut().is_some());
    let original_pc = has_calls.then_some(Opr::Slot(slots));
    slots += has_calls as u32;
    let argument_words = ops().map(|op| match op {
        LirOp::Move { dst: Opr::Out(n), .. } => *n as usize + 1,
        LirOp::ArrayCopy { args, .. } => args.len(),
        op if op.clone().info_mut().is_some() => ARGUMENTS,
        _ => 0,
    }).max().unwrap_or(0);
    let arguments = 8 * argument_words as i32;
    let frame_size = (arguments + 8 * slots as i32 + 15) & !15;
    let mut s = LirAssembler { a, env, labels, frame_size, arguments, first_lock, slow_paths: vec![], debug_info: vec![], calls, handlers: vec![], faults: vec![] };
    let calls_methods = ops().any(|op| matches!(op, LirOp::Call { .. } | LirOp::ArrayCopy { .. }));
    let stack_overflow = s.a.build_frame(s.frame_size, calls_methods);
    let jumped_back_to = backward_targets(lir, code);
    for &b in code {
        // align_backward_branch_target
        if jumped_back_to.contains(&b) { s.a.align(8); }
        for op in &lir.blocks[b.idx()] { s.op(op); }
    }
    s.emit_slow_paths();
    if let Some(l) = stack_overflow { s.a.stack_overflow(l); }
    s.emit_handler_entries();
    let (unwind, deoptimization) = s.a.frame_exits(s.frame_size, env);
    let frame_size = s.frame_size as usize + 8;
    let original_pc = original_pc.map_or(0, |o| s.stack_offset(o) as usize);
    let (entries, call_sites) = s.calls.finish(&mut s.a);
    let faults = s.faults.into_iter().map(|(poll, entry)| (poll, s.a.position_of(entry))).collect();
    CompiledCode { code: s.a.finish(), entries, call_sites, debug_info: s.debug_info, frame_size, unwind, deoptimization, original_pc, faults, dependencies: vec![], objects: vec![] }
}

fn backward_targets(lir: &Lir, code: &[BlockId]) -> Vec<BlockId> {
    let mut seen = vec![];
    let mut targets = vec![];
    for &b in code {
        seen.push(b);
        for op in &lir.blocks[b.idx()] {
            if let LirOp::Jump(to) | LirOp::Branch { to, .. } = op { if seen.contains(to) { targets.push(*to); } }
        }
    }
    targets
}

fn wide(ty: BasicType) -> bool { matches!(ty, BasicType::Long | BasicType::Object) }
fn cpu(o: Opr) -> Reg { match o { Opr::Cpu(r) => r, o => unreachable!("{o:?} is not a CPU register") } }
fn fpu(o: Opr) -> Xmm { match o { Opr::Fpu(x) => x, o => unreachable!("{o:?} is not an FPU register") } }

/// `unsigned`: after a comparison of unsigned integers, or of floating-point values.
fn cc(cond: Cond, unsigned: bool) -> Cc {
    match (cond, unsigned) {
        (Cond::Eq, _) => Cc::Equal,
        (Cond::Ne, _) => Cc::NotEqual,
        (Cond::Lt, false) => Cc::Less,
        (Cond::Ge, false) => Cc::GreaterEqual,
        (Cond::Gt, false) => Cc::Greater,
        (Cond::Le, false) => Cc::LessEqual,
        (Cond::Lt, true) => Cc::Below,
        (Cond::Ge, true) => Cc::AboveEqual,
        (Cond::Gt, true) => Cc::Above,
        (Cond::Le, true) => Cc::BelowEqual,
    }
}

fn mem(a: Address) -> Mem {
    match a.index {
        Some((index, scale)) => Mem::indexed(cpu(a.base), cpu(index), scale, a.disp),
        None => Mem::new(cpu(a.base), a.disp),
    }
}

const THREAD_OBJECT: Mem = Mem::new(THREAD, THREAD_OBJECT_OFFSET);

impl LirAssembler<'_> {
    /// Bytes from the stack pointer.
    fn stack_offset(&self, o: Opr) -> i32 {
        match o {
            Opr::Out(n) => 8 * n as i32,
            Opr::Slot(n) => self.arguments + 8 * n as i32,
            // Above the frame, rbp and the return address.
            Opr::Arg(n) => self.frame_size + 16 + 8 * n as i32,
            o => unreachable!("{o:?} is not on the stack"),
        }
    }
    fn stack(&self, o: Opr) -> Mem { Mem::new(Reg::Rsp, self.stack_offset(o)) }
    /// A register, a stack slot, or a floating-point constant in memory.
    fn rm(&mut self, o: Opr) -> Rm {
        match o {
            Opr::Cpu(r) => r.into(),
            Opr::Fpu(x) => x.into(),
            Opr::Const(Const::Float(v)) => self.a.constant(v.to_bits() as u64).into(),
            Opr::Const(Const::Double(v)) => self.a.constant(v.to_bits()).into(),
            o => self.stack(o).into(),
        }
    }

    fn op(&mut self, op: &LirOp) {
        match *op {
            LirOp::Label(b, _) => { let l = self.labels[b.idx()]; self.a.bind(l); }
            LirOp::Move { ty, src, dst } => if src != dst { self.mov(ty, src, dst) },
            LirOp::Binary { op, ty, src, dst } => self.binary(op, ty, src, dst),
            LirOp::Negate { ty, dst } => self.negate(ty, dst),
            LirOp::Shift { op, ty, count, dst } => {
                let kind = match op { ShiftOp::Shl => ShiftKind::Shl, ShiftOp::Shr => ShiftKind::Sar, ShiftOp::Ushr => ShiftKind::Shr };
                match count {
                    Opr::Const(Const::Int(n)) => self.a.shift_imm(wide(ty), kind, cpu(dst), n as u8 & if wide(ty) { 63 } else { 31 }),
                    _ => self.a.shift_cl(wide(ty), kind, cpu(dst)),
                }
            }
            LirOp::Divide { ty, divisor, can_overflow, .. } => self.a.divide(wide(ty), cpu(divisor), can_overflow),
            LirOp::Convert { op, src, dst } => self.convert(op, src, dst),
            LirOp::Compare { op, ty, x, y, dst } => self.compare(op, ty, x, y, cpu(dst)),
            LirOp::Cmp { ty, x, y } => self.cmp(ty, x, y),
            LirOp::Branch { cond, float, unordered, to } => {
                if let Some(u) = unordered { self.a.jcc(Cc::Parity, self.labels[u.idx()]); }
                self.a.jcc(cc(cond, float), self.labels[to.idx()]);
            }
            LirOp::CondMove { cond, ty, src, dst } => {
                let src = self.rm(src);
                self.a.cmov(wide(ty), cc(cond, false), cpu(dst), src);
            }
            LirOp::Predicate { cond, unsigned, x, y, ref info } => {
                self.cmp(BasicType::Int, x, y);
                self.leave_if(cc(cond, unsigned), VmCall::PredicateFailed, vec![], info);
            }
            LirOp::Jump(to) => self.a.jmp(self.labels[to.idx()]),
            LirOp::ProfileBranch { cond, float, taken, not_taken, unordered, temp } => {
                // Nothing here changes the flags.
                let temp = cpu(temp);
                self.a.mov_imm(temp, not_taken as i64);
                self.a.mov_imm(SCRATCH, taken as i64);
                self.a.cmov(true, cc(cond, float), temp, SCRATCH);
                if let Some(cell) = unordered {
                    self.a.mov_imm(SCRATCH, cell as i64);
                    self.a.cmov(true, Cc::Parity, temp, SCRATCH);
                }
                self.a.mov(true, SCRATCH, Mem::new(temp, 0));
                self.a.lea(SCRATCH, Mem::new(SCRATCH, 1));
                self.a.store(true, Mem::new(temp, 0), SCRATCH);
            }
            LirOp::ProfileSwitch { tag, ref keys, cells, temp } => self.profile_switch(cpu(tag), keys, cells, cpu(temp)),
            LirOp::ProfileCount { address } => {
                self.a.mov_imm(SCRATCH, address as i64);
                self.a.alu_imm(true, Alu::Add, Mem::new(SCRATCH, 0), 1);
            }
            LirOp::ProfileType { obj, cells, is_type_check, temp } => self.profile_type(cpu(obj), cells, is_type_check, cpu(temp)),
            LirOp::CountEvent { method, bci, counter, mask, ref info } => {
                self.a.mov_imm(SCRATCH, counter as i64);
                self.a.alu_imm(false, Alu::Add, Mem::new(SCRATCH, 0), InvocationCounter::STEP);
                self.a.mov(false, SCRATCH, Mem::new(SCRATCH, 0));
                self.a.alu_imm(false, Alu::And, SCRATCH, mask as i32);
                let arguments = vec![Argument::Method(method), Argument::Count(bci.map_or(0, |bci| bci + 1))];
                let (entry, back) = self.vm_call(VmCall::CounterOverflow, arguments, None, info);
                self.a.jcc(Cc::Equal, entry);
                self.a.bind(back);
            }
            LirOp::Sqrt { src, dst } => self.a.sse(true, Sse::Sqrt, fpu(dst), fpu(src)),
            LirOp::CallLeaf { function, .. } => {
                self.a.mov_imm(SCRATCH, function as i64);
                self.a.call(SCRATCH);
            }
            LirOp::Safepoint(ref info) => {
                let (entry, back) = self.vm_call(VmCall::Safepoint, vec![], None, info);
                let poll = self.a.safepoint_poll();
                self.faults.push((poll, entry));
                self.a.bind(back);
            }
            LirOp::NullCheck { obj, ref info } => {
                self.a.test(true, cpu(obj), cpu(obj));
                self.leave_if(Cc::Equal, VmCall::ThrowNullPointer, vec![], info);
            }
            LirOp::RangeCheck { index, array, ref info } => {
                let length = Mem::new(cpu(array), ARRAY_LENGTH_OFFSET);
                match index {
                    Opr::Const(Const::Int(i)) => self.a.alu_imm(false, Alu::Cmp, length, i),
                    index => self.a.cmp_mem(false, length, cpu(index)),
                }
                self.leave_if(Cc::BelowEqual, VmCall::ThrowRangeCheck, vec![Argument::Opr(index), Argument::Opr(array)], info);
            }
            LirOp::ZeroCheck { ty, divisor, ref info } => {
                self.a.test(wide(ty), cpu(divisor), cpu(divisor));
                self.leave_if(Cc::Equal, VmCall::ThrowDivisionByZero, vec![], info);
            }
            LirOp::Deoptimize(ref info) => {
                let entry = self.a.new_label();
                self.a.jmp(entry);
                self.slow_paths.push(SlowPath::Vm { entry, back: None, call: VmCall::UncommonTrap, arguments: vec![Argument::Count(TrapReason::Unresolved as usize)], result: None, info: info.clone() });
            }
            LirOp::NullAssert { obj, ref info } => {
                self.a.test(true, cpu(obj), cpu(obj));
                self.leave_if(Cc::NotEqual, VmCall::UncommonTrap, vec![Argument::Count(TrapReason::NullAssert as usize)], info);
            }
            LirOp::Throw { exception, ref info } => {
                let entry = self.a.new_label();
                self.a.jmp(entry);
                self.slow_paths.push(SlowPath::Vm {
                    entry, back: None, call: VmCall::Throw, arguments: vec![Argument::Opr(exception)], result: None, info: info.clone(),
                });
            }
            LirOp::Load { elem, src, dst } => self.load(elem, mem(src), dst),
            LirOp::Store { elem, src, dst } => self.store(elem, src, mem(dst)),
            LirOp::LoadAbsolute { ty, address, dst } => {
                self.a.mov_imm(SCRATCH, address as i64);
                let src = Mem::new(SCRATCH, 0);
                if is_float(ty) { self.a.load_fp(ty == BasicType::Double, fpu(dst), src) } else { self.a.mov(wide(ty), cpu(dst), src) }
            }
            LirOp::StoreAbsolute { ty, src, address } => {
                self.a.mov_imm(SCRATCH, address as i64);
                let dst = Mem::new(SCRATCH, 0);
                match src {
                    Opr::Const(c) => self.a.store_imm(wide(ty), dst, c.as_immediate().expect("an immediate")),
                    Opr::Fpu(x) => self.a.store_fp(ty == BasicType::Double, dst, x),
                    src => self.a.store(wide(ty), dst, cpu(src)),
                }
            }
            LirOp::SetFlag { address } => {
                self.a.mov_imm(SCRATCH, address as i64);
                self.a.store8_imm(Mem::new(SCRATCH, 0), 1);
            }
            LirOp::CardMark(a) => self.a.card_mark(mem(a)),
            LirOp::StoreLoadBarrier => self.a.store_load_barrier(),
            LirOp::CompareAndSwap { elem, at, new, dst } => {
                let (new, dst) = (cpu(new), cpu(dst));
                if elem == ElemType::Ref {
                    self.a.shift_imm(true, ShiftKind::Shr, Reg::Rax, compressed_oops::SHIFT as u8);
                    self.a.mov(true, SCRATCH, new);
                    self.a.shift_imm(true, ShiftKind::Shr, SCRATCH, compressed_oops::SHIFT as u8);
                    self.a.lock_cmpxchg(false, mem(at), SCRATCH);
                } else {
                    self.a.lock_cmpxchg(elem == ElemType::Long, mem(at), new);
                }
                self.a.setcc(Cc::Equal, dst);
                self.a.movzx8(dst, dst);
            }
            LirOp::Exchange { elem, update, at, value } => {
                let (w, value) = (elem == ElemType::Long, cpu(value));
                match update {
                    Update::Add => self.a.lock_xadd(w, mem(at), value),
                    Update::Set if elem == ElemType::Ref => {
                        self.a.shift_imm(true, ShiftKind::Shr, value, compressed_oops::SHIFT as u8);
                        self.a.xchg(false, mem(at), value);
                        self.a.shift_imm(true, ShiftKind::Shl, value, compressed_oops::SHIFT as u8);
                    }
                    Update::Set => self.a.xchg(w, mem(at), value),
                }
            }
            LirOp::NotStaticField { obj, offset, class, ref info } => {
                let fine = self.a.new_label();
                self.a.alu_imm(true, Alu::Cmp, cpu(offset), STATIC_FIELD_OFFSET_BASE as i32);
                self.a.jcc(Cc::Less, fine);
                self.a.test(true, cpu(obj), cpu(obj));
                self.a.jcc(Cc::Equal, fine);
                self.a.mov_imm(SCRATCH, class as i64);
                self.a.cmp_mem(false, Mem::new(cpu(obj), KLASS_OFFSET), SCRATCH);
                self.leave_if(Cc::Equal, VmCall::PredicateFailed, vec![], info);
                self.a.bind(fine);
            }
            LirOp::LoadMirror { obj, dst, ref info } => {
                let (entry, back) = self.vm_call(VmCall::Mirror, vec![Argument::Opr(obj)], Some(cpu(dst)), info);
                self.a.mov(false, cpu(dst), Mem::new(cpu(obj), KLASS_OFFSET));
                self.a.mov(true, cpu(dst), Mem::new(cpu(dst), offset_of!(ClassFile, java_mirror) as i32));
                self.a.test(true, cpu(dst), cpu(dst));
                self.a.jcc(Cc::Equal, entry);
                self.a.bind(back);
            }
            LirOp::LinkCallSite { class, index, dst, ref info } => {
                let (entry, back) = self.vm_call(VmCall::LinkCallSite, vec![Argument::Klass(class), Argument::Count(index)], Some(cpu(dst)), info);
                // SAFETY: classes stay as long as the VM.
                let link = unsafe { &*class }.resolved_indy.cell(index).as_ptr();
                self.a.mov_imm(SCRATCH, link as i64);
                self.a.mov(true, cpu(dst), Mem::new(SCRATCH, 0));
                self.a.test(true, cpu(dst), cpu(dst));
                self.a.jcc(Cc::Equal, entry);
                self.a.cmp8_imm(Mem::new(cpu(dst), 0), 0);
                self.a.jcc(Cc::NotEqual, entry);
                self.a.bind(back);
            }
            LirOp::LoadAppendix { site, dst } => {
                self.a.mov(true, cpu(dst), Mem::new(cpu(site), (CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, appendix)) as i32));
            }
            LirOp::RegisterFinalizer { obj, temp, ref info } => {
                let (entry, back) = self.vm_call(VmCall::RegisterFinalizer, vec![Argument::Opr(obj)], None, info);
                self.a.mov(false, cpu(temp), Mem::new(cpu(obj), KLASS_OFFSET));
                self.a.load_zx8(cpu(temp), Mem::new(cpu(temp), offset_of!(ClassFile, has_finalizer) as i32));
                self.a.test(false, cpu(temp), cpu(temp));
                self.a.jcc(Cc::NotEqual, entry);
                self.a.bind(back);
            }
            LirOp::LoadCurrentThread { dst } => self.a.mov(true, cpu(dst), THREAD_OBJECT),
            LirOp::ArrayCopy { method, ref args, ref info } => self.array_copy(method, args.len(), info),
            LirOp::MaskBoolean { array, dst } => {
                let bytes = self.a.new_label();
                self.a.mov(false, SCRATCH, Mem::new(cpu(array), KLASS_OFFSET));
                self.a.cmp8_imm(Mem::new(SCRATCH, offset_of!(ClassFile, array_elem) as i32), ElemType::Boolean as i8);
                self.a.jcc(Cc::NotEqual, bytes);
                self.a.alu_imm(false, Alu::And, cpu(dst), 1);
                self.a.bind(bytes);
            }
            LirOp::AllocateObject { klass, dst, ref info } => {
                let dst = cpu(dst);
                self.allocation(VmCall::NewInstance, vec![Argument::Klass(klass)], dst, info, |a, slow| a.allocate_object(klass, dst, 0, slow));
            }
            LirOp::AllocateArray { klass, length, dst, ref info } => {
                let (arguments, length, dst) = (vec![Argument::Klass(klass), Argument::Opr(length)], cpu(length), cpu(dst));
                self.allocation(VmCall::NewArray, arguments, dst, info, |a, slow| a.allocate_array(klass, length, dst, 0, true, slow));
            }
            LirOp::CheckCast { obj, klass, temp, ref info } => {
                let check = if info.deoptimizes { VmCall::CheckReceiver } else { VmCall::CheckCast };
                let (entry, back) = self.vm_call(check, vec![Argument::Klass(klass), Argument::Opr(obj)], None, info);
                self.a.test(true, cpu(obj), cpu(obj));
                self.a.jcc(Cc::Equal, back);
                self.a.mov(false, cpu(temp), Mem::new(cpu(obj), KLASS_OFFSET));
                self.a.subtype_check(cpu(temp), klass, back, entry);
                self.a.jmp(entry);
                self.a.bind(back);
            }
            LirOp::InstanceOf { obj, klass, temp, dst, ref info } => {
                let arguments = vec![Argument::Klass(klass), Argument::Opr(obj)];
                let (entry, back) = self.vm_call(VmCall::InstanceOf, arguments, Some(cpu(dst)), info);
                let is = self.a.new_label();
                self.a.mov_imm(cpu(dst), 0);
                self.a.test(true, cpu(obj), cpu(obj));
                self.a.jcc(Cc::Equal, back);
                self.a.mov(false, cpu(temp), Mem::new(cpu(obj), KLASS_OFFSET));
                self.a.subtype_check(cpu(temp), klass, is, entry);
                self.a.jmp(back);
                self.a.bind(is);
                self.a.mov_imm(cpu(dst), 1);
                self.a.bind(back);
            }
            LirOp::IsInstance { klass, obj, temp, dst, ref info } => {
                let (entry, back) = self.vm_call(VmCall::InstanceOf, vec![Argument::Opr(klass), Argument::Opr(obj)], Some(cpu(dst)), info);
                let is = self.a.new_label();
                self.a.mov_imm(cpu(dst), 0);
                for o in [klass, obj] {
                    self.a.test(true, cpu(o), cpu(o));
                    self.a.jcc(Cc::Equal, back);
                }
                self.a.mov(false, cpu(temp), Mem::new(cpu(obj), KLASS_OFFSET));
                self.a.klass_subtype_check(cpu(temp), cpu(klass), is, entry);
                self.a.jmp(back);
                self.a.bind(is);
                self.a.mov_imm(cpu(dst), 1);
                self.a.bind(back);
            }
            LirOp::StoreCheck { value, array, temps, ref info } => {
                let (entry, back) = self.vm_call(VmCall::StoreCheck, vec![Argument::Opr(array), Argument::Opr(value)], None, info);
                self.a.test(true, cpu(value), cpu(value));
                self.a.jcc(Cc::Equal, back);
                // If it can't, the VM throws.
                self.a.store_check(cpu(value), cpu(array), temps.map(cpu), back, entry);
                self.a.bind(back);
            }
            LirOp::AllocateMultiArray { klass, rank, dst, ref info } => {
                let arguments = vec![Argument::Klass(klass), Argument::Count(rank)];
                let (entry, back) = self.vm_call(VmCall::NewMultiArray, arguments, Some(cpu(dst)), info);
                self.a.jmp(entry);
                self.a.bind(back);
            }
            LirOp::Call { target, ref info, .. } => self.call(target, info),
            LirOp::MonitorEnter { obj, temps: [_, temp], ref info } => {
                let (entry, back) = self.vm_call(VmCall::MonitorEnter, vec![Argument::Opr(obj)], None, info);
                self.a.lock_object(cpu(obj), cpu(temp), entry);
                self.a.bind(back);
            }
            LirOp::MonitorExit { obj, temps: [_, temp], ref info } => {
                let (entry, back) = self.vm_call(VmCall::MonitorExit, vec![Argument::Opr(obj)], None, info);
                self.a.unlock_object(cpu(obj), cpu(temp), entry);
                self.a.bind(back);
            }
            LirOp::SetLockedObject { lock, obj } => {
                let slot = self.stack(self.lock_slot(lock));
                self.a.store(true, slot, cpu(obj));
            }
            LirOp::LoadLockedObject { lock, dst } => {
                let slot = self.stack(self.lock_slot(lock));
                self.a.mov(true, cpu(dst), slot);
            }
            LirOp::LoadSlot { ty, src, dst } => match dst {
                Opr::Fpu(x) => self.a.load_fp(ty == BasicType::Double, x, mem(src)),
                dst => self.a.mov(wide(ty), cpu(dst), mem(src)),
            },
            LirOp::LoadException { dst } => self.a.load_exception(cpu(dst)),
            LirOp::Return { .. } => {
                self.a.remove_frame(self.frame_size);
                self.a.ret();
            }
        }
    }

    /// LIR_Assembler::emit_arraycopy
    fn array_copy(&mut self, method: *const MethodInfo, args: usize, info: &Info) {
        let (entry, back) = (self.a.new_label(), self.a.new_label());
        for (i, &r) in INT_ARGS[..args].iter().enumerate() { self.a.store(true, Mem::new(Reg::Rsp, 8 * i as i32), r); }
        self.a.mov(true, Reg::Rdi, THREAD);
        self.a.mov_imm(SCRATCH, generic_arraycopy as usize as i64);
        self.a.call(SCRATCH);
        self.a.test(false, Reg::Rax, Reg::Rax);
        self.a.jcc(Cc::Equal, entry);
        self.a.bind(back);
        self.slow_paths.push(SlowPath::ArrayCopy { entry, back, method, args, info: info.clone() });
    }

    fn call(&mut self, target: CallTarget, info: &Info) {
        self.calls.call_target(&mut self.a, target);
        self.add_call_info(info);
    }

    fn lock_slot(&self, lock: usize) -> Opr { Opr::Slot(self.first_lock + lock as u32) }

    /// Of the call that ends here (add_call_info_here).
    fn add_call_info(&mut self, info: &Info) {
        let place = |o: Opr| match o {
            Opr::Cpu(r) => saved_register_offset(r),
            Opr::Fpu(x) => saved_float_register_offset(x),
            o => self.stack_offset(o),
        };
        let locks: Box<[_]> = info.locks.iter().map(|lock| lock.map(|lock| place(self.lock_slot(lock)))).collect();
        let oops = info.oops.iter().map(|&o| place(o)).chain(locks.iter().flatten().copied()).collect();
        let source = |&(ty, o): &(BasicType, Opr)| (ty, match o {
            Opr::Const(c) => ValueSource::Constant(c.bits()),
            o => ValueSource::Frame(place(o)),
        });
        let states = info.states.iter().map(|s| FrameState {
            locals: s.locals.iter().map(|v| v.as_ref().map(source)).collect(),
            stack: s.stack.iter().map(source).collect(),
            resume: s.resume,
            locked: Box::default(),
        }).collect();
        self.debug_info.push(DebugInfo { pc_offset: self.a.position(), positions: info.positions.as_slice().into(), locks, oops, handlers: Box::default(), states, objects: Box::default() });
        self.handlers.push(info.handlers.clone());
    }

    /// LIR_Assembler::emit_exception_entries: the moves to a handler, if any, for each
    /// call that can throw.
    fn emit_handler_entries(&mut self) {
        for (call, handlers) in std::mem::take(&mut self.handlers).into_iter().enumerate() {
            self.debug_info[call].handlers = handlers.into_iter().map(|h| {
                let block = self.labels[h.block.idx()];
                if h.moves.is_empty() { return ((h.depth, h.bci), self.a.position_of(block)); }
                let entry = self.a.position();
                for op in &h.moves { self.op(op); }
                self.a.jmp(block);
                ((h.depth, h.bci), entry)
            }).collect();
        }
    }

    /// Call the VM in a slow path: where it starts and where it comes back.
    fn vm_call(&mut self, call: VmCall, arguments: Vec<Argument>, result: Option<Reg>, info: &Info) -> (Label, Label) {
        let (entry, back) = (self.a.new_label(), self.a.new_label());
        self.slow_paths.push(SlowPath::Vm { entry, back: Some(back), call, arguments, result, info: info.clone() });
        (entry, back)
    }
    fn leave_if(&mut self, cc: Cc, call: VmCall, arguments: Vec<Argument>, info: &Info) {
        let (call, arguments) = if info.deoptimizes { (VmCall::PredicateFailed, vec![]) } else { (call, arguments) };
        let entry = self.a.new_label();
        self.a.jcc(cc, entry);
        self.slow_paths.push(SlowPath::Vm { entry, back: None, call, arguments, result: None, info: info.clone() });
    }

    fn load(&mut self, elem: ElemType, src: Mem, dst: Opr) {
        match elem {
            ElemType::Boolean | ElemType::Byte => self.a.load_sx8(cpu(dst), src),
            ElemType::Char => self.a.movzx16(cpu(dst), src),
            ElemType::Short => self.a.movsx16(cpu(dst), src),
            ElemType::Int => self.a.mov(false, cpu(dst), src),
            ElemType::Long => self.a.mov(true, cpu(dst), src),
            ElemType::Float | ElemType::Double => self.a.load_fp(elem == ElemType::Double, fpu(dst), src),
            ElemType::Ref => self.a.load_heap_oop(cpu(dst), src),
        }
    }

    fn store(&mut self, elem: ElemType, src: Opr, dst: Mem) {
        if let Opr::Const(c) = src {
            let v = c.as_immediate().expect("an immediate");
            return match elem {
                ElemType::Boolean | ElemType::Byte => self.a.store8_imm(dst, v as i8),
                ElemType::Char | ElemType::Short => self.a.store16_imm(dst, v as i16),
                // A reference is null.
                _ => self.a.store_imm(elem == ElemType::Long, dst, v),
            };
        }
        match elem {
            ElemType::Boolean | ElemType::Byte => self.a.store8(dst, cpu(src)),
            ElemType::Char | ElemType::Short => self.a.store16(dst, cpu(src)),
            ElemType::Int => self.a.store(false, dst, cpu(src)),
            ElemType::Long => self.a.store(true, dst, cpu(src)),
            ElemType::Float | ElemType::Double => self.a.store_fp(elem == ElemType::Double, dst, fpu(src)),
            ElemType::Ref => self.a.store_heap_oop(dst, cpu(src)),
        }
    }

    /// Where a slow path starts and comes back, for an allocation that always takes it if there
    /// is no fast one.
    fn allocation(&mut self, call: VmCall, arguments: Vec<Argument>, dst: Reg, info: &Info, fast: impl FnOnce(&mut Assembler, Label)) {
        let (entry, back) = self.vm_call(call, arguments, Some(dst), info);
        if self.env.fast_allocation { fast(&mut self.a, entry) } else { self.a.jmp(entry) }
        self.a.bind(back);
    }

    /// LIR_Assembler::type_profile_helper: count the class of `obj`.
    fn profile_type(&mut self, obj: Reg, cells: usize, is_type_check: bool, klass: Reg) {
        let done = self.a.new_label();
        let cell = |i: usize| Mem::new(SCRATCH, 8 * i as i32);
        self.a.mov_imm(SCRATCH, cells as i64);
        if is_type_check {
            let not_null = self.a.new_label();
            self.a.test(true, obj, obj);
            self.a.jcc(Cc::NotEqual, not_null);
            self.a.store_imm(true, cell(NULL_SEEN_CELL), 1);
            self.a.jmp(done);
            self.a.bind(not_null);
        }
        self.a.mov(false, klass, Mem::new(obj, KLASS_OFFSET));
        for (class, count) in (0..TYPE_PROFILE_WIDTH).map(row_cells) {
            let next = self.a.new_label();
            self.a.cmp_mem(true, cell(class), klass);
            self.a.jcc(Cc::NotEqual, next);
            self.a.alu_imm(true, Alu::Add, cell(count), 1);
            self.a.jmp(done);
            self.a.bind(next);
        }
        for (class, count) in (0..TYPE_PROFILE_WIDTH).map(row_cells) {
            let next = self.a.new_label();
            self.a.alu_imm(true, Alu::Cmp, cell(class), 0);
            self.a.jcc(Cc::NotEqual, next);
            self.a.store(true, cell(class), klass);
            self.a.store_imm(true, cell(count), 1);
            self.a.jmp(done);
            self.a.bind(next);
        }
        self.a.alu_imm(true, Alu::Add, cell(0), 1);
        self.a.bind(done);
    }

    /// Count the case that `tag` selects.
    fn profile_switch(&mut self, tag: Reg, keys: &[i32], cells: usize, index: Reg) {
        let (default, done) = (self.a.new_label(), self.a.new_label());
        self.a.mov_imm(SCRATCH, cells as i64);
        if keys.windows(2).all(|k| k[0].checked_add(1) == Some(k[1])) {
            self.a.mov(false, index, tag);
            self.a.alu_imm(false, Alu::Sub, index, keys.first().copied().unwrap_or(0));
            self.a.alu_imm(false, Alu::Cmp, index, keys.len() as i32);
            self.a.jcc(Cc::AboveEqual, default);
            self.a.alu_imm(true, Alu::Add, Mem::indexed(SCRATCH, index, 3, 8), 1);
            self.a.jmp(done);
        } else {
            for (i, &key) in keys.iter().enumerate() {
                let next = self.a.new_label();
                self.a.alu_imm(false, Alu::Cmp, tag, key);
                self.a.jcc(Cc::NotEqual, next);
                self.a.alu_imm(true, Alu::Add, Mem::new(SCRATCH, 8 * (i as i32 + 1)), 1);
                self.a.jmp(done);
                self.a.bind(next);
            }
        }
        self.a.bind(default);
        self.a.alu_imm(true, Alu::Add, Mem::new(SCRATCH, 0), 1);
        self.a.bind(done);
    }

    /// Leaves the flags alone: moves can be between a compare and its branch.
    fn mov(&mut self, ty: BasicType, src: Opr, dst: Opr) {
        let (w, double) = (wide(ty), ty == BasicType::Double);
        match (src, dst) {
            (Opr::Cpu(s), Opr::Cpu(d)) => self.a.mov(w, d, s),
            (Opr::Cpu(s), _) => { let d = self.stack(dst); self.a.store(w, d, s) }
            (Opr::Fpu(s), Opr::Fpu(d)) => self.a.movaps(d, s),
            (Opr::Fpu(s), _) => { let d = self.stack(dst); self.a.store_fp(double, d, s) }
            (Opr::Const(c), Opr::Cpu(d)) => match c {
                // The upper half of an int's register has no meaning.
                Const::Int(v) => self.a.mov_imm(d, v as u32 as i64),
                Const::Long(v) => self.a.mov_imm(d, v),
                Const::Null => self.a.mov_imm(d, 0),
                c => unreachable!("{c:?} for a CPU register"),
            },
            (Opr::Const(c), Opr::Fpu(d)) => match c {
                Const::Float(v) if v.to_bits() == 0 => self.a.xorps(d, d),
                Const::Double(v) if v.to_bits() == 0 => self.a.xorps(d, d),
                _ => { let s = self.rm(src); self.a.load_fp(double, d, s) }
            },
            (Opr::Const(c), _) => {
                let bits = match c {
                    Const::Int(v) => v as i64,
                    Const::Long(v) => v,
                    Const::Float(v) => v.to_bits() as i32 as i64,
                    Const::Double(v) => v.to_bits() as i64,
                    Const::Null => 0,
                };
                let (d, w) = (self.stack(dst), matches!(c, Const::Long(_) | Const::Double(_) | Const::Null));
                if let Ok(v) = i32::try_from(bits) { return self.a.store_imm(w, d, v); }
                self.a.mov_imm(SCRATCH, bits);
                self.a.store(w, d, SCRATCH);
            }
            (_, Opr::Cpu(d)) => { let s = self.stack(src); self.a.mov(w, d, s) }
            (_, Opr::Fpu(d)) => { let s = self.stack(src); self.a.load_fp(double, d, s) }
            // stack2stack. The scratch registers can hold another value of a sequence
            // of moves.
            _ => {
                let (s, d) = (self.stack(src), self.stack(dst));
                self.a.push_mem(s);
                self.a.pop_mem(d);
            }
        }
    }

    fn binary(&mut self, op: BinOp, ty: BasicType, src: Opr, dst: Opr) {
        if is_float(ty) {
            let op = match op {
                BinOp::Add => Sse::Add,
                BinOp::Sub => Sse::Sub,
                BinOp::Mul => Sse::Mul,
                BinOp::Div => Sse::Div,
                op => unreachable!("{op:?} of {ty:?}"),
            };
            let src = self.rm(src);
            return self.a.sse(ty == BasicType::Double, op, fpu(dst), src);
        }
        let (w, d) = (wide(ty), cpu(dst));
        let imm = match src { Opr::Const(c) => Some(c.as_immediate().expect("an immediate")), _ => None };
        let alu = match op {
            BinOp::Add => Alu::Add,
            BinOp::Sub => Alu::Sub,
            BinOp::And => Alu::And,
            BinOp::Or => Alu::Or,
            BinOp::Xor => Alu::Xor,
            BinOp::Mul => return match imm {
                Some(v) => self.a.imul_imm(w, d, d, v),
                None => { let s = self.rm(src); self.a.imul(w, d, s) }
            },
            BinOp::Div => unreachable!("division of {ty:?}"),
        };
        match imm {
            Some(v) => self.a.alu_imm(w, alu, d, v),
            None => { let s = self.rm(src); self.a.alu(w, alu, d, s) }
        }
    }

    fn negate(&mut self, ty: BasicType, dst: Opr) {
        if !is_float(ty) { return self.a.neg(wide(ty), cpu(dst)); }
        let double = ty == BasicType::Double;
        self.a.mov_imm(SCRATCH, if double { i64::MIN } else { 1 << 31 });
        self.a.mov_to_xmm(double, FPU_SCRATCH, SCRATCH);
        self.a.xorps(fpu(dst), FPU_SCRATCH);
    }

    fn cmp(&mut self, ty: BasicType, x: Opr, y: Opr) {
        if is_float(ty) {
            let y = self.rm(y);
            return self.a.ucomis(ty == BasicType::Double, fpu(x), y);
        }
        let (w, x) = (wide(ty), cpu(x));
        match y {
            Opr::Const(c) => match c.as_immediate().expect("compared to an integer") {
                0 => self.a.test(w, x, x),
                v => self.a.alu_imm(w, Alu::Cmp, x, v),
            },
            y => { let y = self.rm(y); self.a.alu(w, Alu::Cmp, x, y) }
        }
    }

    /// comp_l2i, comp_fd2i
    fn compare(&mut self, op: CompareOp, ty: BasicType, x: Opr, y: Opr, dst: Reg) {
        self.cmp(ty, x, y);
        let done = self.a.new_label();
        if op == CompareOp::NanIsGreater {
            self.a.mov_imm(dst, 1);
            self.a.jcc(Cc::Parity, done);
            self.a.jcc(Cc::Above, done);
            self.a.mov_imm(dst, 0);
            self.a.jcc(Cc::Equal, done);
            self.a.mov_imm(dst, -1i32 as u32 as i64);
        } else {
            self.a.mov_imm(dst, -1i32 as u32 as i64);
            if op == CompareOp::NanIsLess { self.a.jcc(Cc::Parity, done); }
            self.a.jcc(if op == CompareOp::Long { Cc::Less } else { Cc::Below }, done);
            self.a.setcc(Cc::NotEqual, dst);
            self.a.movzx8(dst, dst);
        }
        self.a.bind(done);
    }

    fn convert(&mut self, op: Conversion, src: Opr, dst: Opr) {
        use Conversion::*;
        match op {
            I2l => self.a.movsxd(cpu(dst), cpu(src)),
            L2i => self.a.mov(false, cpu(dst), cpu(src)),
            I2b => self.a.movsx8(cpu(dst), cpu(src)),
            I2c => self.a.movzx16(cpu(dst), cpu(src)),
            I2s => self.a.movsx16(cpu(dst), cpu(src)),
            I2f | I2d | L2f | L2d => {
                // The instruction keeps the upper part, and so would have to wait
                // for the last write to it.
                self.a.xorps(fpu(dst), fpu(dst));
                self.a.cvt_int_to_fp(matches!(op, I2d | L2d), matches!(op, L2f | L2d), fpu(dst), cpu(src));
            }
            FloatToBits | DoubleToBits => self.a.mov_from_xmm(op == DoubleToBits, cpu(dst), fpu(src)),
            BitsToFloat | BitsToDouble => self.a.mov_to_xmm(op == BitsToDouble, fpu(dst), cpu(src)),
            F2d => self.a.cvt_fp(false, fpu(dst), fpu(src)),
            D2f => self.a.cvt_fp(true, fpu(dst), fpu(src)),
            F2i | F2l | D2i | D2l => {
                let (double, w, src, dst) = (matches!(op, D2i | D2l), matches!(op, F2l | D2l), fpu(src), cpu(dst));
                self.a.cvt_fp_to_int(double, w, dst, src);
                // The smallest integer, the only one that subtracting 1 overflows.
                self.a.alu_imm(w, Alu::Cmp, dst, 1);
                let (entry, back) = (self.a.new_label(), self.a.new_label());
                self.a.jcc(Cc::Overflow, entry);
                self.a.bind(back);
                self.slow_paths.push(SlowPath::Saturate { entry, back, double, w, src, dst });
            }
        }
    }

    fn emit_slow_paths(&mut self) {
        for path in std::mem::take(&mut self.slow_paths) {
            match path {
                SlowPath::Vm { entry, back, call, arguments, result, info } => {
                    self.a.bind(entry);
                    for (i, argument) in arguments.into_iter().enumerate() {
                        let place = Mem::new(Reg::Rsp, 8 * i as i32);
                        match argument {
                            Argument::Klass(k) => {
                                self.a.mov_imm(SCRATCH, k as i64);
                                self.a.store(true, place, SCRATCH);
                            }
                            Argument::Method(m) => {
                                self.a.mov_imm(SCRATCH, m as i64);
                                self.a.store(true, place, SCRATCH);
                            }
                            Argument::Count(n) => self.a.store_imm(true, place, n as i32),
                            Argument::Opr(Opr::Const(c)) => self.a.store_imm(true, place, c.as_immediate().expect("an int")),
                            Argument::Opr(o) => self.a.store(true, place, cpu(o)),
                        }
                    }
                    self.a.mov_imm(SCRATCH, self.env.stub(call) as i64);
                    self.a.call(SCRATCH);
                    self.add_call_info(&info);
                    if let Some(r) = result { self.a.mov(true, r, RESULT); }
                    if let Some(back) = back { self.a.jmp(back); }
                }
                SlowPath::ArrayCopy { entry, back, method, args, info } => {
                    self.a.bind(entry);
                    for (i, &r) in INT_ARGS[..args].iter().enumerate() { self.a.mov(true, r, Mem::new(Reg::Rsp, 8 * i as i32)); }
                    self.call(CallTarget::Method(method), &info);
                    self.a.jmp(back);
                }
                SlowPath::Saturate { entry, back, double, w, src, dst } => {
                    self.a.bind(entry);
                    self.a.saturate(double, w, src, dst, back);
                }
            }
        }
    }
}
