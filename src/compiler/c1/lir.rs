//! C1's low-level representation (c1_LIR): instructions close to the machine's,
//! on virtual registers until linear scan replaces them.

use super::ir::{BlockId, CompareOp, Cond, Const, Conversion, ShiftOp};
use crate::compiler::ci::intrinsics::Update;
use crate::compiler::asm::x86_64::{Reg, Xmm};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::{call_site::CallTarget, signature::BasicType};
use crate::compiler::code::nmethod::Resume;
use crate::runtime::types::ElemType;

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Opr {
    Virtual(u32),
    Cpu(Reg),
    Fpu(Xmm),
    /// A spill slot of this frame.
    Slot(u32),
    /// The nth word of the arguments that the caller left on the stack.
    Arg(u32),
    /// The nth word of the arguments that this frame has on the stack for a call.
    Out(u32),
    Const(Const),
}

impl Opr {
    pub(crate) fn is_register(self) -> bool { matches!(self, Opr::Virtual(_) | Opr::Cpu(_) | Opr::Fpu(_)) }
    pub(crate) fn is_stack(self) -> bool { matches!(self, Opr::Slot(_) | Opr::Arg(_) | Opr::Out(_)) }
}

pub(crate) fn is_float(ty: BasicType) -> bool { matches!(ty, BasicType::Float | BasicType::Double) }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum BinOp { Add, Sub, Mul, Div, And, Or, Xor }

/// `[base + index << scale + disp]`
#[derive(Copy, Clone, Debug)]
pub(crate) struct Address {
    pub(crate) base: Opr,
    /// A long, or an int that isn't negative.
    pub(crate) index: Option<(Opr, u8)>,
    pub(crate) disp: i32,
}

/// Of an instruction that can call something (CodeEmitInfo).
#[derive(Clone, Debug, Default)]
pub(crate) struct Info {
    /// The method and the bytecode, and those of the calls that it is inlined in.
    pub(crate) positions: Vec<(*const MethodInfo, usize)>,
    /// By position: the lock of a synchronized method (Scope::lock).
    pub(crate) locks: Vec<Option<usize>>,
    /// Where references are that live on after the instruction. Known after
    /// register allocation.
    pub(crate) oops: Vec<Opr>,
    pub(crate) handlers: Vec<HandlerEntry>,
    /// By position; or none.
    pub(crate) states: Vec<StateValues>,
    /// Instead of throwing, go on in the interpreter.
    pub(crate) deoptimizes: bool,
}

/// What the interpreter goes on with (FrameState).
#[derive(Clone, Debug)]
pub(crate) struct StateValues {
    pub(crate) locals: Vec<Option<(BasicType, Opr)>>,
    pub(crate) stack: Vec<(BasicType, Opr)>,
    pub(crate) resume: Resume,
}

impl StateValues {
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Opr> {
        self.locals.iter_mut().flatten().chain(&mut self.stack).map(|v| &mut v.1)
    }
}

/// How an exception goes from an instruction to a handler.
#[derive(Clone, Debug)]
pub(crate) struct HandlerEntry {
    pub(crate) block: BlockId,
    /// Its index in `Info::positions`, and its bytecode.
    pub(crate) depth: usize,
    pub(crate) bci: usize,
    /// The handler's phis: type, value for this instruction, register of the phi.
    pub(crate) phis: Vec<(BasicType, Opr, Opr)>,
    /// To where the handler expects its values. Known after register allocation.
    pub(crate) moves: Vec<LirOp>,
}

#[derive(Clone, Debug)]
pub(crate) enum LirOp {
    /// The start of a block. An exception handler has its phis from a HandlerEntry.
    Label(BlockId, Vec<Opr>),
    Move { ty: BasicType, src: Opr, dst: Opr },
    /// dst = dst op src
    Binary { op: BinOp, ty: BasicType, src: Opr, dst: Opr },
    Negate { ty: BasicType, dst: Opr },
    /// By a constant or rcx.
    Shift { op: ShiftOp, ty: BasicType, count: Opr, dst: Opr },
    /// rax and rdx = the quotient and the remainder of rax by the divisor, which
    /// isn't 0, and only -1 if `can_overflow`. `dst` is the one of the two wanted.
    Divide { ty: BasicType, divisor: Opr, dst: Opr, can_overflow: bool },
    Convert { op: Conversion, src: Opr, dst: Opr },
    /// dst = -1, 0 or 1
    Compare { op: CompareOp, ty: BasicType, x: Opr, y: Opr, dst: Opr },
    /// Set the flags for the branches that follow.
    Cmp { ty: BasicType, x: Opr, y: Opr },
    /// Go to `unordered` first if floating-point operands were.
    Branch { cond: Cond, float: bool, unordered: Option<BlockId>, to: BlockId },
    Jump(BlockId),
    /// Between Cmp and Branch, whose flags it keeps: add one to the cell of the branch that
    /// will be taken. `unordered`: that for floating-point operands without an order.
    ProfileBranch { cond: Cond, float: bool, taken: usize, not_taken: usize, unordered: Option<usize>, temp: Opr },
    /// `cells`: the first is for none of the keys.
    ProfileSwitch { tag: Opr, keys: Vec<i32>, cells: usize, temp: Opr },
    ProfileCount { address: usize },
    ProfileType { obj: Opr, cells: usize, is_type_check: bool, temp: Opr },
    CountEvent { method: *const MethodInfo, bci: Option<usize>, counter: usize, mask: u32, info: Info },
    /// dst = src if the condition holds
    CondMove { cond: Cond, ty: BasicType, src: Opr, dst: Opr },
    Sqrt { src: Opr, dst: Opr },
    /// Call a C function that needs no Java frame, with floating-point arguments in the
    /// first registers (call_runtime_leaf). The result is in rax or xmm0.
    CallLeaf { function: usize, args: usize, result: Opr },
    /// Stop here if the VM wants a safepoint.
    Safepoint(Info),
    /// Throw a NullPointerException for null.
    NullCheck { obj: Opr, info: Info },
    /// Throw if an int isn't an index of the array.
    RangeCheck { index: Opr, array: Opr, info: Info },
    /// Throw an ArithmeticException for 0.
    ZeroCheck { ty: BasicType, divisor: Opr, info: Info },
    /// Of an element or a field.
    Load { elem: ElemType, src: Address, dst: Opr },
    Store { elem: ElemType, src: Opr, dst: Address },
    /// Of a static field or a constant: a word, with a reference as it is.
    LoadAbsolute { ty: BasicType, address: usize, dst: Opr },
    StoreAbsolute { ty: BasicType, src: Opr, address: usize },
    /// Store 1 in a byte.
    SetFlag { address: usize },
    /// A reference was stored there.
    CardMark(Address),
    StoreLoadBarrier,
    /// If `at` has what rax has, atomically store `new` there. dst = whether it did.
    CompareAndSwap { elem: ElemType, at: Address, new: Opr, dst: Opr },
    /// Atomically store `value` at `at`, or add it. `value` = what was there.
    Exchange { elem: ElemType, update: Update, at: Address, value: Opr },
    /// Deoptimize if `offset` is that of a static field of the class whose mirror `obj` is.
    NotStaticField { obj: Opr, offset: Opr, class: *const ClassFile, info: Info },
    /// Of an object that isn't null.
    LoadMirror { obj: Opr, dst: Opr, info: Info },
    LinkCallSite { class: *const ClassFile, index: usize, dst: Opr, info: Info },
    LoadAppendix { site: Opr, dst: Opr },
    RegisterFinalizer { obj: Opr, temp: Opr, info: Info },
    LoadCurrentThread { dst: Opr },
    /// Copy here if there is nothing to throw or to look up, or else call `method`.
    ArrayCopy { method: *const MethodInfo, args: Vec<Opr>, info: Info },
    /// Keep the lowest bit of `dst` if it goes to an array of booleans.
    MaskBoolean { array: Opr, dst: Opr },
    AllocateObject { klass: *const ClassFile, dst: Opr, info: Info },
    AllocateArray { klass: *const ClassFile, length: Opr, dst: Opr, info: Info },
    /// Throw a ClassCastException unless `obj` is null or of the class.
    CheckCast { obj: Opr, klass: *const ClassFile, temp: Opr, info: Info },
    InstanceOf { obj: Opr, klass: *const ClassFile, temp: Opr, dst: Opr, info: Info },
    IsInstance { klass: Opr, obj: Opr, temp: Opr, dst: Opr, info: Info },
    /// Throw an ArrayStoreException unless `value` is null or fits in the array.
    StoreCheck { value: Opr, array: Opr, temps: [Opr; 2], info: Info },
    Throw { exception: Opr, info: Info },
    /// Go on in the interpreter: always, or unless an object is null.
    Deoptimize(Info),
    NullAssert { obj: Opr, info: Info },
    /// Deoptimize if the condition holds for two ints.
    Predicate { cond: Cond, unsigned: bool, x: Opr, y: Opr, info: Info },
    /// Allocate an array of arrays. The lengths are in the words after the arguments
    /// of calls to the VM.
    AllocateMultiArray { klass: *const ClassFile, rank: usize, dst: Opr, info: Info },
    /// With the arguments where the calling convention has them; these are in
    /// registers. The result is in rax or xmm0.
    Call { target: CallTarget, args: Vec<Opr>, result: Option<Opr>, info: Info },
    /// Of an object that isn't null. `temps` has rax.
    MonitorEnter { obj: Opr, temps: [Opr; 2], info: Info },
    MonitorExit { obj: Opr, temps: [Opr; 2], info: Info },
    /// Keep the object that a synchronized method locks, to unlock it if an exception
    /// leaves the method.
    SetLockedObject { lock: usize, obj: Opr },
    LoadLockedObject { lock: usize, dst: Opr },
    /// Of a value in a slot of the interpreter.
    LoadSlot { ty: BasicType, src: Address, dst: Opr },
    /// At the start of an exception handler.
    LoadException { dst: Opr },
    /// With the value in rax or xmm0.
    Return { value: Option<Opr> },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode { Input, Temp, Output }

/// How much an operand needs a register (IntervalUseKind).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UseKind { None, LoopEnd, Should, Must }

/// Registers that linear scan hands out: not rsp, rbp, the thread and the
/// scratch registers.
pub(crate) const CPU_REGS: [Reg; 12] = [Reg::Rsi, Reg::Rdi, Reg::Rbx, Reg::Rax, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9,
    Reg::R11, Reg::R13, Reg::R14, Reg::R12];
pub(crate) const FPU_REGS: u8 = 15;
pub(crate) use crate::compiler::runtime::macro_assembler::{FPU_SCRATCH, SCRATCH};

fn all_registers() -> impl Iterator<Item = Opr> {
    CPU_REGS.into_iter().map(Opr::Cpu).chain((0..FPU_REGS).map(|x| Opr::Fpu(Xmm(x))))
}

impl LirOp {
    /// LIR_OpVisitState: all register operands. An operand that has to stay in
    /// place while the instruction changes other registers is a Temp as well.
    pub(crate) fn visit(&mut self, f: &mut dyn FnMut(&mut Opr, Mode, UseKind)) {
        use {Mode::*, UseKind::*};
        let mut reg = |o: &mut Opr, mode, kind| if o.is_register() { f(o, mode, kind) };
        macro_rules! address {
            ($a:expr) => {{
                reg(&mut $a.base, Input, Must);
                if let Some((index, _)) = &mut $a.index { reg(index, Input, Must); }
            }};
        }
        match self {
            LirOp::Move { src, dst, .. } => {
                let kind = if src.is_stack() { None } else if src.is_register() && dst.is_register() { Should } else { Must };
                reg(src, Input, if dst.is_register() { Should } else { Must });
                reg(dst, Output, kind);
            }
            LirOp::Binary { src, dst, .. } | LirOp::CondMove { src, dst, .. } => {
                reg(src, Input, Should);
                reg(dst, Input, Must);
                reg(dst, Output, Must);
            }
            LirOp::Negate { dst, .. } => { reg(dst, Input, Must); reg(dst, Output, Must); }
            LirOp::Shift { count, dst, .. } => {
                reg(count, Input, Must);
                reg(dst, Input, Must);
                reg(dst, Output, Must);
            }
            LirOp::Divide { divisor, dst, .. } => {
                reg(divisor, Input, Must);
                reg(divisor, Temp, Must);
                reg(&mut Opr::Cpu(Reg::Rax), Input, Must);
                reg(&mut Opr::Cpu(Reg::Rax), Temp, Must);
                reg(&mut Opr::Cpu(Reg::Rdx), Temp, Must);
                reg(dst, Output, Must);
            }
            LirOp::Convert { src, dst, .. } | LirOp::Sqrt { src, dst } => { reg(src, Input, Must); reg(dst, Output, Must); }
            LirOp::Compare { x, y, dst, .. } => { reg(x, Input, Must); reg(y, Input, Should); reg(dst, Output, Must); }
            LirOp::Cmp { x, y, .. } | LirOp::Predicate { x, y, .. } => { reg(x, Input, Must); reg(y, Input, Should); }
            LirOp::CallLeaf { args, result, .. } => {
                for i in 0..*args { reg(&mut Opr::Fpu(Xmm(i as u8)), Input, Must); }
                all_registers().for_each(|mut r| reg(&mut r, Temp, None));
                reg(result, Output, Must);
            }
            LirOp::ArrayCopy { args, .. } => {
                for a in args { reg(a, Input, Must); }
                all_registers().for_each(|mut r| reg(&mut r, Temp, None));
            }
            LirOp::CompareAndSwap { at, new, dst, .. } => {
                reg(&mut Opr::Cpu(Reg::Rax), Input, Must);
                reg(&mut Opr::Cpu(Reg::Rax), Temp, Must);
                address!(at);
                reg(new, Input, Must);
                reg(dst, Output, Must);
            }
            LirOp::Exchange { at, value, .. } => { address!(at); reg(value, Input, Must); reg(value, Output, Must); }
            LirOp::Call { args, result, .. } => {
                for a in args { reg(a, Input, Must); }
                all_registers().for_each(|mut r| reg(&mut r, Temp, None));
                if let Some(r) = result { reg(r, Output, Must); }
            }
            LirOp::ProfileBranch { temp, .. } => reg(temp, Temp, Must),
            LirOp::ProfileSwitch { tag: x, temp, .. } | LirOp::ProfileType { obj: x, temp, .. } | LirOp::RegisterFinalizer { obj: x, temp, .. } => {
                reg(x, Input, Must);
                reg(x, Temp, Must);
                reg(temp, Temp, Must);
            }
            LirOp::MonitorEnter { obj, temps, .. } | LirOp::MonitorExit { obj, temps, .. } => {
                reg(obj, Input, Must);
                reg(obj, Temp, Must);
                for t in temps { reg(t, Temp, Must); }
            }
            LirOp::NullCheck { obj: x, .. } | LirOp::NullAssert { obj: x, .. } | LirOp::ZeroCheck { divisor: x, .. } | LirOp::Throw { exception: x, .. }
            | LirOp::StoreAbsolute { src: x, .. } | LirOp::SetLockedObject { obj: x, .. } | LirOp::Return { value: Some(x) } => reg(x, Input, Must),
            LirOp::RangeCheck { index: x, array: y, .. } | LirOp::NotStaticField { obj: x, offset: y, .. } => { reg(x, Input, Must); reg(y, Input, Must); }
            LirOp::Load { src, dst, .. } | LirOp::LoadSlot { src, dst, .. } => { address!(src); reg(dst, Output, Must); }
            LirOp::Store { src, dst, .. } => { reg(src, Input, Must); address!(dst); }
            LirOp::LoadAbsolute { dst, .. } | LirOp::LinkCallSite { dst, .. } | LirOp::AllocateObject { dst, .. } | LirOp::AllocateMultiArray { dst, .. }
            | LirOp::LoadException { dst } | LirOp::LoadCurrentThread { dst } | LirOp::LoadLockedObject { dst, .. } => reg(dst, Output, Must),
            LirOp::CardMark(a) => address!(a),
            LirOp::LoadAppendix { site, dst } => { reg(site, Input, Must); reg(dst, Output, Must); }
            LirOp::MaskBoolean { array, dst } => { reg(array, Input, Must); reg(dst, Input, Must); reg(dst, Output, Must); }
            LirOp::AllocateArray { length: x, dst, .. } | LirOp::LoadMirror { obj: x, dst, .. } => {
                reg(x, Input, Must);
                reg(x, Temp, Must);
                reg(dst, Output, Must);
            }
            LirOp::CheckCast { obj, temp, .. } => {
                reg(obj, Input, Must);
                reg(obj, Temp, Must);
                reg(temp, Temp, Must);
            }
            LirOp::InstanceOf { obj, temp, dst, .. } => {
                reg(obj, Input, Must);
                reg(obj, Temp, Must);
                reg(temp, Temp, Must);
                reg(dst, Output, Must);
            }
            LirOp::IsInstance { klass, obj, temp, dst, .. } => {
                for o in [klass, obj] { reg(o, Input, Must); reg(o, Temp, Must); }
                reg(temp, Temp, Must);
                reg(dst, Output, Must);
            }
            LirOp::StoreCheck { value, array, temps, .. } => {
                for o in [value, array] { reg(o, Input, Must); reg(o, Temp, Must); }
                for t in temps { reg(t, Temp, Must); }
            }
            LirOp::Label(_, phis) => for p in phis { reg(p, Output, None); },
            LirOp::Branch { .. } | LirOp::Jump(_) | LirOp::Safepoint(_) | LirOp::Deoptimize(_) | LirOp::SetFlag { .. }
            | LirOp::StoreLoadBarrier | LirOp::ProfileCount { .. } | LirOp::CountEvent { .. } | LirOp::Return { value: Option::None } => {}
        }
        // They have to be in place when the exception comes or the interpreter goes on.
        let Some(info) = self.info_mut() else { return };
        let of_handlers = info.handlers.iter_mut().flat_map(|h| &mut h.phis).map(|phi| &mut phi.1);
        for value in of_handlers.chain(info.states.iter_mut().flat_map(StateValues::values_mut)) {
            if value.is_register() { f(value, Input, None); }
            if value.is_register() { f(value, Temp, None); }
        }
    }

    /// It loses all registers. A call to the VM isn't one: its stub saves them.
    pub(crate) fn is_call(&self) -> bool { matches!(self, LirOp::CallLeaf { .. } | LirOp::Call { .. } | LirOp::ArrayCopy { .. }) }

    pub(crate) fn info_mut(&mut self) -> Option<&mut Info> {
        match self {
            LirOp::Safepoint(info) | LirOp::Deoptimize(info) | LirOp::NullCheck { info, .. } | LirOp::NullAssert { info, .. } | LirOp::Predicate { info, .. } | LirOp::RangeCheck { info, .. } | LirOp::ZeroCheck { info, .. }
            | LirOp::AllocateObject { info, .. } | LirOp::AllocateArray { info, .. } | LirOp::CheckCast { info, .. }
            | LirOp::InstanceOf { info, .. } | LirOp::IsInstance { info, .. } | LirOp::StoreCheck { info, .. } | LirOp::Throw { info, .. }
            | LirOp::AllocateMultiArray { info, .. } | LirOp::Call { info, .. } | LirOp::MonitorEnter { info, .. }
            | LirOp::MonitorExit { info, .. } | LirOp::NotStaticField { info, .. } | LirOp::LoadMirror { info, .. } | LirOp::LinkCallSite { info, .. } | LirOp::RegisterFinalizer { info, .. }
            | LirOp::ArrayCopy { info, .. } | LirOp::CountEvent { info, .. } => Some(info),
            _ => None,
        }
    }
}

pub(crate) struct Lir {
    /// By block.
    pub(crate) blocks: Vec<Vec<LirOp>>,
    /// The types of the virtual registers.
    pub(crate) virtuals: Vec<BasicType>,
}

/// Make moves that happen at once into a sequence. No two have the same
/// destination. `scratch` makes a place to break a cycle.
pub(crate) fn sequentialize(mut moves: Vec<(BasicType, Opr, Opr)>, mut scratch: impl FnMut(BasicType) -> Opr) -> Vec<LirOp> {
    let mut out = vec![];
    moves.retain(|(_, src, dst)| src != dst);
    while !moves.is_empty() {
        let free = moves.iter().position(|&(_, _, dst)| !moves.iter().any(|&(_, src, _)| src == dst));
        if let Some(i) = free {
            let (ty, src, dst) = moves.swap_remove(i);
            out.push(LirOp::Move { ty, src, dst });
        } else {
            // Only cycles are left.
            let (ty, src, _) = moves[0];
            let temp = scratch(ty);
            out.push(LirOp::Move { ty, src, dst: temp });
            for m in &mut moves { if m.1 == src { m.1 = temp; } }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sequentialize() {
        let (a, b, c, d) = (Opr::Cpu(Reg::Rax), Opr::Cpu(Reg::Rbx), Opr::Cpu(Reg::Rcx), Opr::Slot(0));
        let int = BasicType::Int;
        let moves = vec![(int, a, b), (int, b, c), (int, c, a), (int, a, d), (int, d, d)];
        let mut values = vec![(a, 'a'), (b, 'b'), (c, 'c'), (d, 'd')];
        for op in sequentialize(moves, |_| Opr::Cpu(SCRATCH)) {
            let LirOp::Move { src, dst, .. } = op else { unreachable!() };
            let v = values.iter().find(|x| x.0 == src).unwrap().1;
            values.retain(|x| x.0 != dst);
            values.push((dst, v));
        }
        let at = |o| values.iter().find(|x| x.0 == o).unwrap().1;
        assert_eq!((at(a), at(b), at(c), at(d)), ('c', 'a', 'b', 'a'));
    }
}
