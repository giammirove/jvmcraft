//! Machine nodes (share/opto/machnode.hpp), what they need of registers (regmask.hpp and the
//! operand classes of x86_64.ad), and the blocks they are in (block.hpp).

use super::graph::{Bar, Callee, Cell, Test, VectorOp};
use super::types::{Kind, Type};
#[cfg(target_arch = "x86_64")]
use super::types::Lane;
use crate::compiler::code::nmethod::BoxCache;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::operations::{Alu, CountBits, ShiftKind, Sse};
#[cfg(target_arch = "x86_64")]
use crate::compiler::asm::x86_64::{has_avx, Reg, Xmm};
use crate::class_loader::class_file::ClassFile;
#[cfg(target_arch = "x86_64")]
use super::arrays::EQUAL_PLACES;
use crate::compiler::ci::intrinsics::Rounding;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::code::nmethod::Resume;
use crate::compiler::runtime::stubs::ArgLocation;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::macro_assembler::{FPU_SCRATCH, SCRATCH};
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::stubs::THREAD;
use crate::compiler::runtime::vm_calls::TrapReason;

/// Where `Callee::CopyElements` takes its operands.
#[cfg(target_arch = "x86_64")]
pub(super) const COPY_PLACES: [Reg; 5] = [Reg::Rsi, Reg::Rax, Reg::Rdi, Reg::Rcx, Reg::Rdx];

/// Where `Callee::Sort` takes its operands. The last one, if there are seven arguments, is on the stack.
#[cfg(target_arch = "x86_64")]
pub(super) const SORT_PLACES: [Reg; 6] = [Reg::Rdi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9, Reg::Rax];

/// A set of registers: the integer ones, and from 16 on the floating-point ones.
#[cfg(target_arch = "x86_64")]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct RegMask(pub(super) u32);

#[cfg(target_arch = "x86_64")]
impl RegMask {
    pub(super) const NONE: RegMask = RegMask(0);
    pub(super) const INT: RegMask = RegMask(0xffff & !(1 << Reg::Rsp as u32 | 1 << THREAD as u32 | 1 << SCRATCH as u32));
    pub(super) const FLOAT: RegMask = RegMask((0xffff & !(1 << FPU_SCRATCH.0)) << 16);
    /// Compiled code keeps no register for its caller.
    pub(super) const ALL: RegMask = RegMask(u32::MAX);
    /// What a C function doesn't keep.
    pub(super) const C_CALL: RegMask = RegMask(!(1 << Reg::Rbx as u32 | 1 << Reg::Rbp as u32 | 1 << Reg::R12 as u32 | 1 << Reg::R13 as u32 | 1 << Reg::R14 as u32 | 1 << Reg::R15 as u32));
    pub(super) const fn int(r: Reg) -> Self { RegMask(1 << r as u32) }
    pub(super) const fn float(x: Xmm) -> Self { RegMask(1 << (16 + x.0)) }
    pub(super) fn and(self, other: Self) -> Self { RegMask(self.0 & other.0) }
    pub(super) fn or(self, other: Self) -> Self { RegMask(self.0 | other.0) }
    pub(super) fn without(self, other: Self) -> Self { RegMask(self.0 & !other.0) }
    pub(super) fn is_empty(self) -> bool { self.0 == 0 }
    pub(super) fn len(self) -> u32 { self.0.count_ones() }
    pub(super) fn has(self, register: u8) -> bool { self.0 >> register & 1 != 0 }
    /// RegMask::find_first_elem: the one that the allocator takes if nothing speaks for another.
    pub(super) fn first(self) -> Option<u8> { Self::ORDER.iter().map(|&r| r as u8).chain(16..32).find(|&r| self.has(r)) }
    /// chunk0 in x86_64.ad. Intel's performance cores follow a chain of pointers at half the speed
    /// in rbp: they don't prefetch for its loads.
    const ORDER: [Reg; 16] = {
        use Reg::*;
        [R10, R11, R8, R9, R12, Rcx, Rbx, Rdi, Rdx, Rsi, Rax, Rbp, R13, R14, R15, Rsp]
    };
}

/// The value of a machine node; after register allocation has started, a live range.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct V(pub(super) u32);
impl V { pub(super) fn idx(self) -> usize { self.0 as usize } }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Compared {
    /// `w`: 64 bits instead of 32.
    Signed { w: bool },
    Unsigned { w: bool },
    /// The operands' common bits, to zero.
    Bits { w: bool },
    Float { double: bool },
}

/// The second operand of a comparison.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum With { Register, Immediate(i32), Constant(u64) }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct Comparison { pub(super) of: Compared, pub(super) with: With }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Extension { Signed8, Signed16, Signed32, Zero8, Zero16, Zero32 }

/// base + (index << scale) + disp, with those that are there among the first operands. `is_int`:
/// the index is an int that isn't negative (indPosIndexScaleOffset). The upper half of the register
/// of an int is 0, as each instruction for 32 bits leaves it, unless the int is negative.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct Address { pub(super) base: bool, pub(super) index: bool, pub(super) is_int: bool, pub(super) scale: u8, pub(super) disp: i64 }

impl Address {
    pub(super) fn operands(self) -> usize { self.base as usize + self.index as usize }
}

/// What x86 can do with an operand from memory.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum MemoryOp { Alu { w: bool, op: Alu }, Mul { w: bool }, Float { double: bool, op: Sse } }

/// `w`: 64 bits instead of 32. `double`: f64 instead of f32.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Inst {
    /// Where the caller has put it.
    Param(ArgLocation, Kind),
    /// A value for each path into the block.
    Phi,
    Con(Type),
    Copy(Kind),
    /// Into another register if need be.
    Add { w: bool },
    AddImm { w: bool, imm: i32 },
    /// base + (index << scale) + disp
    Lea { w: bool, scale: u8, disp: i32 },
    Alu { w: bool, op: Alu },
    AluImm { w: bool, op: Alu, imm: i32 },
    Mul { w: bool },
    MulImm { w: bool, imm: i32 },
    MulHigh,
    Shift { w: bool, kind: ShiftKind },
    ShiftImm { w: bool, kind: ShiftKind, count: u8 },
    Neg { w: bool },
    /// `can_overflow`: the least number divided by -1.
    Divide { w: bool, can_overflow: bool },
    Remainder { w: bool, can_overflow: bool },
    Extend(Extension),
    Float { double: bool, op: Sse },
    /// With a constant from memory.
    FloatCon { double: bool, op: Sse, bits: u64 },
    FloatNeg { double: bool },
    FloatAbs { double: bool },
    Abs { w: bool },
    MinMax { w: bool, is_max: bool },
    CountBits { w: bool, op: CountBits },
    ReverseBytes { w: bool },
    Sqrt,
    Round(Rounding),
    /// A call of a C function of numbers.
    Math(usize),
    /// The same bits, from one kind of register to the other.
    Move { from: Kind },
    Thread,
    IntToFloat { w: bool, double: bool },
    FloatToInt { w: bool, double: bool },
    /// From this format to the other.
    FloatToFloat { double: bool },
    /// -1, 0 or 1
    Order(Comparison),
    /// 0 or 1
    Set(Comparison, Test),
    /// The second operand if it holds, or else the first. Those of the comparison come behind them.
    Choose(Kind, Comparison, Test),
    /// Of vectors of this kind; of `First` and `Upper`, that is the operand.
    Vector(VectorOp, Kind),
    ConvertVector { from: Kind, to: Kind, signed: bool },
    /// vzeroupper: the instructions for single floating-point values are slow while there is
    /// something in the upper halves of the registers.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    ZeroUpper,

    Load(Cell, Address),
    /// The second operand is loaded (addI_rReg_mem and its like). Those of the address come behind the first one.
    WithMemory(MemoryOp, Address),
    /// The value is the last operand, or a constant. A reference in the heap marks its card.
    Store(Cell, Address, Option<i32>),
    /// Whether the first operand is an instance of this class, or of the one in the second.
    IsInstance(Option<*const ClassFile>),
    MemBar(Bar),
    /// The nth word of the arguments on the stack, for the call behind it.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    StoreArgument(usize),
    Call(Callee),
    /// What the call before has left in the register for its result.
    CallResult(Kind),
    /// CreateEx: the exception that came here.
    CaughtException,

    SafePoint,
    // The ends of blocks.
    /// To the first successor if it holds, or else to the second.
    Branch(Comparison, Test),
    /// The access of an object before it has found out whether that is null: to the successor
    /// `null` if so (MachNullCheck).
    NullCheck { null: usize },
    Jump,
    Return,
    Trap(TrapReason),
    /// Behind a call: to the first successor, if it `returns`. The others are its handlers.
    Catch { returns: bool },
}

impl Inst {
    /// What reads or writes an object first of all.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(super) fn is_access(self) -> bool { matches!(self, Inst::Load(..) | Inst::Store(..) | Inst::WithMemory(..) | Inst::IsInstance(_)) }
    pub(super) fn is_end(self) -> bool { matches!(self, Inst::Branch(..) | Inst::NullCheck { .. } | Inst::Jump | Inst::Return | Inst::Trap(_) | Inst::Catch { .. }) }
    /// What stays where it is among its like.
    pub(super) fn is_pinned(self) -> bool { self.is_end() || matches!(self, Inst::SafePoint | Inst::Phi | Inst::Param(..) | Inst::MemBar(_)
            | Inst::StoreArgument(_) | Inst::Call(_) | Inst::CallResult(_) | Inst::CaughtException) }
    /// Something that has to happen, whether or not its value is used.
    pub(super) fn is_effect(self) -> bool { self.is_pinned() || matches!(self, Inst::Store(..)) }
}

#[cfg(target_arch = "x86_64")]
impl Inst {
    /// The register that the nth operand has to be in.
    pub(super) fn fixed_use(self, i: usize, class: Class) -> Option<RegMask> {
        match (self, i) {
            (Inst::Shift { .. }, 1) => Some(RegMask::int(Reg::Rcx)),
            (Inst::Divide { .. } | Inst::Remainder { .. } | Inst::MulHigh, 0) => Some(RegMask::int(Reg::Rax)),
            (Inst::Math(_), i) => Some(RegMask::float(Xmm(i as u8))),
            (Inst::Return, 0) => Some(if class == Class::Float { RegMask::float(Xmm(0)) } else { RegMask::int(Reg::Rax) }),
            _ => None,
        }
    }
    /// The register that the result is in.
    pub(super) fn fixed_def(self) -> Option<RegMask> {
        match self {
            Inst::Param(ArgLocation::Int(r), _) => Some(RegMask::int(r)),
            Inst::Param(ArgLocation::Float(x), _) => Some(RegMask::float(x)),
            Inst::Divide { .. } => Some(RegMask::int(Reg::Rax)),
            Inst::Remainder { .. } | Inst::MulHigh => Some(RegMask::int(Reg::Rdx)),
            Inst::Math(_) => Some(RegMask::float(Xmm(0))),
            Inst::CallResult(kind) => Some(if kind.is_float() { RegMask::float(Xmm(0)) } else { RegMask::int(Reg::Rax) }),
            _ => None,
        }
    }
    /// Where operands may not be, as it is overwritten before they are read.
    pub(super) fn not_for_uses(self) -> RegMask {
        match self {
            Inst::Divide { .. } | Inst::Remainder { .. } => RegMask::int(Reg::Rdx),
            Inst::Call(Callee::Java(_) | Callee::ArrayCopy(_)) => RegMask::NONE,
            Inst::Call(_) | Inst::IsInstance(_) => self.kills(),
            _ => RegMask::NONE,
        }
    }
    /// The registers that lose their value, besides that of the result.
    pub(super) fn kills(self) -> RegMask {
        match self {
            Inst::Divide { .. } | Inst::Remainder { .. } | Inst::MulHigh => RegMask::int(Reg::Rax).or(RegMask::int(Reg::Rdx)),
            Inst::Call(Callee::Java(_) | Callee::ArrayCopy(_)) => RegMask::ALL,
            Inst::Math(_) | Inst::Call(Callee::Leaf(_) | Callee::CopyElements(_) | Callee::ArrayHash(_) | Callee::Sort { .. }) => RegMask::C_CALL,
            Inst::Call(Callee::ArraysEqual { .. }) => [Reg::Rax, Reg::Rcx].into_iter().chain(EQUAL_PLACES).fold(RegMask::NONE, |all, r| all.or(RegMask::int(r))),
            // The VM's stubs keep all registers. These are for the result, and to compute with.
            Inst::Call(Callee::StoreCheck | Callee::MonitorEnter | Callee::MonitorExit) => RegMask::int(Reg::Rax).or(RegMask::int(Reg::Rcx)),
            Inst::Call(_) | Inst::IsInstance(_) => RegMask::int(Reg::Rax),
            _ => RegMask::NONE,
        }
    }
    /// Whether code is called that only keeps the lower halves of the registers for vectors.
    pub(super) fn kills_vectors(self) -> bool { matches!(self, Inst::Call(_) | Inst::Math(_) | Inst::SafePoint | Inst::IsInstance(_)) }
    pub(super) fn has_vectors(self) -> bool {
        matches!(self, Inst::Vector(..) | Inst::ConvertVector { .. } | Inst::Copy(Kind::Vector(..)) | Inst::Load(Cell::Vector(..), _) | Inst::Store(Cell::Vector(..), ..))
    }
    /// The result takes the place of the first operand.
    pub(super) fn is_two_address(self) -> bool {
        matches!(self, Inst::Alu { .. } | Inst::AluImm { .. } | Inst::Mul { .. } | Inst::Shift { .. } | Inst::ShiftImm { .. } | Inst::Neg { .. }
            | Inst::Abs { .. } | Inst::MinMax { .. } | Inst::Choose(..) | Inst::ReverseBytes { .. } | Inst::WithMemory(MemoryOp::Alu { .. } | MemoryOp::Mul { .. }, _))
            // mulD_reg_reg_reg and its like
            || matches!(self, Inst::Float { .. } | Inst::FloatCon { .. } | Inst::FloatNeg { .. } | Inst::FloatAbs { .. } | Inst::WithMemory(MemoryOp::Float { .. }, _)) && !has_avx()
    }
    /// Whether the two operands can be exchanged.
    pub(super) fn commutes(self) -> bool {
        match self {
            Inst::Alu { op, .. } => matches!(op, Alu::And | Alu::Or | Alu::Xor | Alu::Add),
            Inst::Float { op, .. } => matches!(op, Sse::Add | Sse::Mul),
            Inst::Mul { .. } | Inst::MinMax { .. } => true,
            _ => false,
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Int,
    /// A reference, that the collector updates.
    Ref,
    Float,
    /// In the same registers, all 32 bytes.
    Vector,
}

#[cfg(target_arch = "x86_64")]
impl Class {
    pub(super) fn of(num: Kind) -> Self { if let Kind::Vector(..) = num { Class::Vector } else if num.is_float() { Class::Float } else if num == Kind::Ref { Class::Ref } else { Class::Int } }
    pub(super) fn mask(self) -> RegMask { if matches!(self, Class::Float | Class::Vector) { RegMask::FLOAT } else { RegMask::INT } }
    /// The kind of a copy.
    pub(super) fn kind(self) -> Kind { match self { Class::Int => Kind::Long, Class::Ref => Kind::Ref, Class::Float => Kind::Double, Class::Vector => Kind::Vector(Lane::Byte, 32) } }
    /// Words in the frame.
    pub(super) fn words(self) -> usize { if self == Class::Vector { 4 } else { 1 } }
    pub(super) fn has_registers_of(self, other: Class) -> bool { self.mask() == other.mask() }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum StateValue {
    /// Its bits.
    Constant(u64),
    /// Among the uses.
    Use(usize),
    /// Among the objects of the node.
    Object(usize),
}

/// An object that only the interpreter needs (ObjectValue).
#[derive(Clone, Debug)]
pub(super) struct ObjectState {
    pub(super) class: *const ClassFile,
    pub(super) length: Option<usize>,
    /// The number of the field or element, and what it has. The others are 0.
    pub(super) fields: Vec<(usize, BasicType, StateValue)>,
    pub(super) cache: Option<BoxCache>,
}

/// What the interpreter needs of an activation (JVMState with its values).
#[derive(Clone, Debug)]
pub(super) struct Scope {
    pub(super) method: *const MethodInfo,
    pub(super) bci: usize,
    pub(super) resume: Resume,
    /// What a synchronized method has locked, among the uses.
    pub(super) lock: Option<usize>,
    /// None: dead, or the second half of the one before.
    pub(super) locals: Vec<Option<(BasicType, StateValue)>>,
    pub(super) stack: Vec<(BasicType, StateValue)>,
    /// As in `FrameState`, of `Machine::objects`.
    pub(super) locked: Box<[(bool, usize)]>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Operand {
    Value(V),
    /// The nth word of the spill area.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    Slot(u32),
}

impl Operand {
    pub(super) fn value(self) -> Option<V> { if let Operand::Value(v) = self { Some(v) } else { None } }
}

/// Most have few, which need no memory of their own.
pub(super) type Uses = smallvec::SmallVec<[Operand; 4]>;

#[derive(Clone, Debug)]
pub(super) struct Machine {
    pub(super) inst: Inst,
    pub(super) def: Option<Operand>,
    /// Those of the instruction, in registers, and then those of the state, wherever they are.
    pub(super) uses: Uses,
    pub(super) operands: usize,
    /// The registers of the operands of a call, by the calling convention.
    #[cfg(target_arch = "x86_64")]
    pub(super) places: Vec<RegMask>,
    /// The outermost activation first.
    pub(super) state: Vec<Scope>,
    pub(super) objects: Vec<ObjectState>,
    /// The exception handlers of a call (`CallData::handlers`).
    pub(super) handlers: Vec<(usize, usize)>,
    /// The references that are needed behind it, once there are registers.
    #[cfg(target_arch = "x86_64")]
    pub(super) oops: Vec<Operand>,
}

impl Machine {
    pub(super) fn new(inst: Inst, def: Option<V>, uses: impl Into<Uses>) -> Self {
        let uses = uses.into();
        Machine {
            inst, def: def.map(Operand::Value), operands: uses.len(), uses, state: vec![], objects: vec![], handlers: vec![],
            #[cfg(target_arch = "x86_64")]
            places: vec![],
            #[cfg(target_arch = "x86_64")]
            oops: vec![],
        }
    }
    #[cfg(target_arch = "x86_64")]
    pub(super) fn copy(num: Kind, to: Operand, from: Operand) -> Self {
        Machine { def: Some(to), ..Machine::new(Inst::Copy(num), None, Uses::from_iter([from])) }
    }
    #[cfg(target_arch = "x86_64")]
    pub(super) fn fixed_use(&self, i: usize, class: Class) -> Option<RegMask> { self.places.get(i).copied().or_else(|| self.inst.fixed_use(i, class)) }
    /// Whether it can call the VM, or a method.
    pub(super) fn has_debug_info(&self) -> bool { matches!(self.inst, Inst::Call(callee) if !callee.is_leaf()) || matches!(self.inst, Inst::SafePoint | Inst::Trap(_) | Inst::IsInstance(_)) }
}

/// A basic block. They are in reverse post-order.
#[derive(Clone, Debug, Default)]
pub(super) struct Block {
    /// In the order of the inputs of a region.
    pub(super) preds: Vec<usize>,
    /// Of a branch: where the condition holds, and where not.
    pub(super) succs: Vec<usize>,
    /// The immediate dominator; of the first block, itself.
    pub(super) idom: usize,
    pub(super) depth: usize,
    /// The header of the innermost loop around it, which can be the block itself.
    pub(super) innermost_loop: Option<usize>,
    /// Of a loop header: that of the loop around its loop.
    pub(super) outer_loop: Option<usize>,
    /// How often it runs for each time that the method does.
    pub(super) frequency: f64,
    pub(super) code: Vec<Machine>,
}

/// The method on its way to code.
pub(super) struct MachineCode {
    pub(super) blocks: Vec<Block>,
    /// By value.
    #[cfg(target_family = "wasm")]
    pub(super) kinds: Vec<Kind>,
    /// Of the live ranges.
    #[cfg(target_arch = "x86_64")]
    pub(super) classes: Vec<Class>,
    /// The words of the frame that spilled values take.
    #[cfg(target_arch = "x86_64")]
    pub(super) slots: Vec<Class>,
}

#[cfg(target_arch = "x86_64")]
impl MachineCode {
    /// With the register of each value (-XX:+PrintOptoAssembly).
    pub(super) fn describe(&self, registers: &[Option<u8>]) -> String {
        let place = |o: &Operand| match o {
            Operand::Slot(slot) => format!("[{slot}]"),
            o => o.value().and_then(|v| registers[v.idx()]).map_or(format!("{o:?}"), |r| if r < 16 { format!("{:?}", super::output::REGS[r as usize]) } else { format!("xmm{}", r - 16) }),
        };
        let places = |operands: &[Operand]| operands.iter().map(place).collect::<Vec<_>>().join(" ");
        let mut text = String::new();
        for (i, b) in self.blocks.iter().enumerate() {
            text += &format!("B{i} from {:?} to {:?}, runs {:.3} times\n", b.preds, b.succs, b.frequency);
            for m in &b.code {
                let (uses, state) = m.uses.split_at(m.operands);
                text += &format!("    {} = {:?} {}", m.def.as_ref().map_or(String::new(), place), m.inst, places(uses));
                if !state.is_empty() { text += &format!(" ({})", places(state)); }
                if m.has_debug_info() { text += &format!(" oops {}", places(&m.oops)); }
                text.push('\n');
            }
        }
        text
    }
    pub(super) fn new_value(&mut self, class: Class) -> V {
        self.classes.push(class);
        V(self.classes.len() as u32 - 1)
    }
    pub(super) fn class(&self, v: V) -> Class { self.classes[v.idx()] }
    /// The loops around a block, from the inside.
    pub(super) fn loops_of(&self, block: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.blocks[block].innermost_loop, |&header| self.blocks[header].outer_loop)
    }
}
