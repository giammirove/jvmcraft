//! C1's high-level representation (c1_Instruction, c1_IR): blocks of values in
//! static single assignment form.

use crate::compiler::ci::intrinsics::Update;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::{call_site::CallTarget, objects::ObjectConstant, signature::BasicType};
use crate::compiler::dependencies::Dependency;
use crate::runtime::types::{ElemType, FieldRef, Slot};

/// Index of an instruction, which is also the value it computes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Value(pub(crate) u32);

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct BlockId(pub(crate) u32);

impl Value { pub(crate) fn idx(self) -> usize { self.0 as usize } }
impl BlockId { pub(crate) fn idx(self) -> usize { self.0 as usize } }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Const { Int(i32), Long(i64), Float(f32), Double(f64), Null }

impl Const {
    /// That of a primitive value in a slot, or null.
    pub(crate) fn of(ty: BasicType, value: Slot) -> Self {
        match ty {
            BasicType::Int => Const::Int(value.as_int()),
            BasicType::Long => Const::Long(value.as_long()),
            BasicType::Float => Const::Float(value.as_float()),
            BasicType::Double => Const::Double(value.as_double()),
            BasicType::Object => Const::Null,
            BasicType::Void => unreachable!("a value of type void"),
        }
    }
    pub(crate) fn ty(self) -> BasicType {
        match self {
            Const::Int(_) => BasicType::Int,
            Const::Long(_) => BasicType::Long,
            Const::Float(_) => BasicType::Float,
            Const::Double(_) => BasicType::Double,
            Const::Null => BasicType::Object,
        }
    }
    pub(crate) fn bits(self) -> u64 {
        match self {
            Const::Int(v) => v as u32 as u64,
            Const::Long(v) => v as u64,
            Const::Float(v) => v.to_bits() as u64,
            Const::Double(v) => v.to_bits(),
            Const::Null => 0,
        }
    }
    /// The value of an int or long, or 0 for null.
    pub(crate) fn as_integer(self) -> Option<i64> {
        match self { Const::Int(v) => Some(v as i64), Const::Long(v) => Some(v), Const::Null => Some(0), _ => None }
    }
    /// For an instruction to hold, sign-extended if it is a long.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn as_immediate(self) -> Option<i32> { self.as_integer().and_then(|v| i32::try_from(v).ok()) }
}

pub(crate) fn is_float(ty: BasicType) -> bool { matches!(ty, BasicType::Float | BasicType::Double) }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArithOp { Add, Sub, Mul, Div, Rem, And, Or, Xor }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShiftOp { Shl, Shr, Ushr }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Conversion { I2l, I2f, I2d, L2i, L2f, L2d, F2i, F2l, F2d, D2i, D2l, D2f, I2b, I2c, I2s,
    /// The same bits (floatToRawIntBits and so on).
    FloatToBits, BitsToFloat, DoubleToBits, BitsToDouble }

/// lcmp, or fcmpl and dcmpl, or fcmpg and dcmpg: the last two differ in the
/// result for NaN.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompareOp { Long, NanIsLess, NanIsGreater }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cond { Eq, Ne, Lt, Ge, Gt, Le }

impl Cond {
    pub(crate) fn holds<T: PartialOrd>(self, x: T, y: T) -> bool {
        match self {
            Cond::Eq => x == y,
            Cond::Ne => x != y,
            Cond::Lt => x < y,
            Cond::Ge => x >= y,
            Cond::Gt => x > y,
            Cond::Le => x <= y,
        }
    }
    pub(crate) fn negate(self) -> Self {
        match self {
            Cond::Eq => Cond::Ne,
            Cond::Ne => Cond::Eq,
            Cond::Lt => Cond::Ge,
            Cond::Ge => Cond::Lt,
            Cond::Gt => Cond::Le,
            Cond::Le => Cond::Gt,
        }
    }
    /// The condition on (y, x) that equals this one on (x, y).
    pub(crate) fn mirror(self) -> Self {
        match self {
            Cond::Lt => Cond::Gt,
            Cond::Gt => Cond::Lt,
            Cond::Le => Cond::Ge,
            Cond::Ge => Cond::Le,
            c => c,
        }
    }
}

/// An index into the locals or the operand stack.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum StateSlot { Local(usize), Stack(usize) }

/// Classes stay where they are as long as the VM.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    Const(Const),
    /// The nth parameter.
    Param(usize),
    /// The nth local, or behind them the object that a synchronized method locks, in the
    /// OSR buffer (HotSpot's UnsafeGet from the OsrEntry).
    OsrLocal { buffer: Value, index: usize },
    /// Its operands are what the predecessors of its block end with in the slot.
    Phi { block: BlockId, slot: StateSlot },
    Arith { op: ArithOp, x: Value, y: Value },
    Negate(Value),
    Shift { op: ShiftOp, x: Value, count: Value },
    Convert { op: Conversion, x: Value },
    Sqrt(Value),
    /// Of a C function that needs no Java frame, with floating-point arguments, if any.
    CallLeaf { function: usize, args: Vec<Value> },
    Compare { op: CompareOp, x: Value, y: Value },
    /// One of two values that aren't floating-point, by a comparison of ints or references.
    IfOp { cond: Cond, x: Value, y: Value, then: Value, otherwise: Value },
    /// A reference constant, from the place that the collector updates.
    LoadConstant { address: usize },
    LoadField { obj: Value, field: FieldRef, volatile: bool },
    StoreField { obj: Value, field: FieldRef, value: Value, volatile: bool },
    LoadStatic { address: usize, volatile: bool },
    /// `modified_oops`: that of the class, if the value is a reference.
    StoreStatic { address: usize, value: Value, volatile: bool, modified_oops: Option<usize> },
    ArrayLength(Value),
    /// The elements of a boolean array count as bytes.
    LoadIndexed { array: Value, index: Value, elem: ElemType },
    StoreIndexed { array: Value, index: Value, elem: ElemType, value: Value },
    NewInstance(*const ClassFile),
    /// Of the array class.
    NewArray { klass: *const ClassFile, length: Value },
    /// Deoptimize unless `obj` is null or of the class: there an
    /// IncompatibleClassChangeError is thrown.
    CheckReceiver { obj: Value, klass: *const ClassFile },
    CheckCast { obj: Value, klass: *const ClassFile },
    InstanceOf { obj: Value, klass: *const ClassFile },
    /// `klass`: the class as a long. Zero stands for a primitive type, which has no instances.
    IsInstance { klass: Value, obj: Value },
    /// An array of arrays, with the lengths of the outer dimensions.
    NewMultiArray { klass: *const ClassFile, lengths: Vec<Value> },
    /// `args` start with the receiver if there is one.
    Invoke { target: CallTarget, has_receiver: bool, args: Vec<Value> },
    MonitorEnter(Value),
    MonitorExit(Value),
    /// Object.getClass
    GetClass(Value),
    /// Of a new object, if its class has a finalizer.
    RegisterFinalizer(Value),
    /// Thread.currentThread
    CurrentThread,
    /// System.arraycopy: `method`, and what it is called with.
    ArrayCopy { method: *const MethodInfo, args: Vec<Value> },
    /// Of jdk.internal.misc.Unsafe: a field, an array element, or without an object, any memory.
    UnsafeGet { obj: Value, offset: Value, elem: ElemType, volatile: bool },
    UnsafePut { obj: Value, offset: Value, elem: ElemType, value: Value, volatile: bool },
    /// 1 if there was `expected`, and now is `new`; or else 0.
    CompareAndSet { obj: Value, offset: Value, elem: ElemType, expected: Value, new: Value },
    /// The value that was there before.
    GetAndUpdate { obj: Value, offset: Value, elem: ElemType, update: Update, value: Value },
    /// Deoptimize if this is a static field, which isn't in the object. `class`: java.lang.Class.
    NotStaticField { obj: Value, offset: Value, class: *const ClassFile },
    /// Unsafe.fullFence, or the others, which on x86 are only for the compiler.
    Fence { full: bool },
    /// In a synchronized method, the object that it locks: keep it, and get it.
    SetLockedObject(Value),
    LockedObject,
    /// At the start of an exception handler.
    ExceptionObject,
    /// The address of the CallSiteLink of an invokedynamic in `class`, linked now if it isn't yet.
    LinkCallSite { class: *const ClassFile, index: usize },
    /// The appendix of a linked call site.
    Appendix(Value),
    /// Of the receiver of an inlined method.
    NullCheck(Value),
    /// Deoptimize unless it is null: for a check against a class that isn't loaded, which
    /// null passes.
    NullAssert(Value),
    /// Count: add one to a cell of a profile.
    ProfileCount { address: usize },
    /// Count the class of an object. `profile`: the first cell. For a type check it can be
    /// null, and for a call it isn't.
    ProfileType { obj: Value, profile: usize, is_type_check: bool },
    /// Count a call of `method`, or a jump back to `bci` in it, and tell the policy when the
    /// bits of `mask` in the counter are zero (increment_event_counter).
    CountEvent { method: *const MethodInfo, bci: Option<usize>, counter: usize, mask: u32 },
    /// Deoptimize if the condition holds: for range checks in front of several accesses.
    RangeCheckPredicate { cond: Cond, unsigned: bool, x: Value, y: Value },
}

impl Node {
    /// The operands, but for a Phi.
    pub(crate) fn operands_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        let mut more: &mut [Value] = &mut [];
        let operands = match self {
            Node::Const(_) | Node::Param(_) | Node::Phi { .. } | Node::LoadConstant { .. } | Node::LoadStatic { .. }
            | Node::NewInstance(_) | Node::ExceptionObject | Node::LockedObject | Node::CurrentThread | Node::Fence { .. }
            | Node::LinkCallSite { .. } | Node::ProfileCount { .. } | Node::CountEvent { .. } => [None, None, None, None],
            Node::NewMultiArray { lengths: all, .. } | Node::Invoke { args: all, .. } | Node::ArrayCopy { args: all, .. } | Node::CallLeaf { args: all, .. } => { more = all; [None, None, None, None] }
            Node::Negate(x) | Node::Sqrt(x) | Node::Convert { x, .. } | Node::LoadField { obj: x, .. } | Node::StoreStatic { value: x, .. }
            | Node::ArrayLength(x) | Node::NewArray { length: x, .. } | Node::CheckCast { obj: x, .. } | Node::CheckReceiver { obj: x, .. }
            | Node::InstanceOf { obj: x, .. } | Node::MonitorEnter(x) | Node::MonitorExit(x) | Node::SetLockedObject(x)
            | Node::OsrLocal { buffer: x, .. } | Node::ProfileType { obj: x, .. } | Node::NullAssert(x) | Node::NullCheck(x) | Node::GetClass(x) | Node::RegisterFinalizer(x) | Node::Appendix(x) => [Some(x), None, None, None],
            Node::IsInstance { klass: x, obj: y } | Node::Arith { x, y, .. } | Node::Compare { x, y, .. } | Node::Shift { x, count: y, .. }
            | Node::StoreField { obj: x, value: y, .. } | Node::LoadIndexed { array: x, index: y, .. }
            | Node::RangeCheckPredicate { x, y, .. } | Node::UnsafeGet { obj: x, offset: y, .. } | Node::NotStaticField { obj: x, offset: y, .. } => [Some(x), Some(y), None, None],
            Node::StoreIndexed { array: x, index: y, value, .. } | Node::UnsafePut { obj: x, offset: y, value, .. }
            | Node::GetAndUpdate { obj: x, offset: y, value, .. } => [Some(x), Some(y), Some(value), None],
            Node::CompareAndSet { obj, offset, expected, new, .. } => [Some(obj), Some(offset), Some(expected), Some(new)],
            Node::IfOp { x, y, then, otherwise, .. } => [Some(x), Some(y), Some(then), Some(otherwise)],
        };
        operands.into_iter().flatten().chain(more)
    }

    /// Whether it can throw, as long as no check has been proved unnecessary.
    pub(crate) fn can_trap(&self, instrs: &[Instr]) -> bool {
        match *self {
            Node::Const(_) | Node::Param(_) | Node::Phi { .. } | Node::Negate(_) | Node::Sqrt(_) | Node::CallLeaf { .. } | Node::Shift { .. } | Node::Convert { .. }
            | Node::Compare { .. } | Node::LoadConstant { .. } | Node::LoadStatic { .. } | Node::StoreStatic { .. }
            | Node::SetLockedObject(_) | Node::LockedObject | Node::ExceptionObject | Node::OsrLocal { .. }
            | Node::NullAssert(_) | Node::IfOp { .. } | Node::RangeCheckPredicate { .. } | Node::CurrentThread | Node::UnsafeGet { .. }
            | Node::UnsafePut { .. } | Node::CompareAndSet { .. } | Node::GetAndUpdate { .. } | Node::NotStaticField { .. } | Node::Fence { .. } | Node::CheckReceiver { .. }
            | Node::ProfileCount { .. } | Node::ProfileType { .. } | Node::CountEvent { .. } | Node::Appendix(_) => false,
            Node::Arith { op, y, .. } => {
                let Instr { ty, ref node, .. } = instrs[y.idx()];
                matches!(op, ArithOp::Div | ArithOp::Rem) && matches!(ty, BasicType::Int | BasicType::Long)
                    && !matches!(node, Node::Const(c) if c.as_integer() != Some(0))
            }
            Node::LoadField { .. } | Node::StoreField { .. } | Node::ArrayLength(_) | Node::LoadIndexed { .. } | Node::StoreIndexed { .. }
            | Node::NewInstance(_) | Node::NewArray { .. } | Node::NewMultiArray { .. } | Node::CheckCast { .. } | Node::InstanceOf { .. } | Node::IsInstance { .. }
            | Node::Invoke { .. } | Node::MonitorEnter(_) | Node::MonitorExit(_) | Node::NullCheck(_) | Node::GetClass(_) | Node::RegisterFinalizer(_) | Node::ArrayCopy { .. }
            | Node::LinkCallSite { .. } => true,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Instr {
    pub(crate) ty: BasicType,
    pub(crate) node: Node,
    pub(crate) scope: ScopeId,
    pub(crate) bci: usize,
    /// Where exceptions that it throws can go.
    pub(crate) handlers: Vec<ExceptionEdge>,
    /// For what can go on in the interpreter.
    pub(crate) state: Option<StateId>,
    /// Of an array access: before its bytecode, for a check in front of it.
    pub(crate) before: Option<StateId>,
    /// Of an instruction that has such a check: whether it can fail.
    pub(crate) needs_null_check: bool,
    pub(crate) needs_range_check: bool,
    /// Instead of throwing, go on in the interpreter with `state`: it was moved
    /// (DeoptimizeOnException).
    pub(crate) deoptimizes: bool,
}

impl Instr {
    pub(crate) fn new(ty: BasicType, node: Node, scope: ScopeId, bci: usize) -> Self {
        Instr { ty, node, scope, bci, handlers: vec![], state: None, before: None, needs_null_check: true, needs_range_check: true, deoptimizes: false }
    }

    /// Whether it can throw or deoptimize (Instruction::can_trap).
    pub(crate) fn can_trap(&self, instrs: &[Instr]) -> bool {
        match self.node {
            Node::LoadField { .. } | Node::StoreField { .. } | Node::ArrayLength(_) | Node::NullCheck(_) => self.needs_null_check,
            Node::LoadIndexed { .. } => self.needs_null_check || self.needs_range_check,
            Node::StoreIndexed { elem, .. } => self.needs_null_check || self.needs_range_check || elem == ElemType::Ref,
            ref node => node.can_trap(instrs),
        }
    }
}

/// From an instruction to an exception handler that covers it (XHandler).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExceptionEdge {
    /// None: the interpreter runs it, for which the frame is deoptimized.
    pub(crate) handler: Option<BlockId>,
    /// How many calls up from the instruction's method the handler's is.
    pub(crate) depth: usize,
    pub(crate) handler_bci: usize,
    /// The index in `Block::exception_states` of the handler, if there is one.
    pub(crate) state: usize,
}

/// How a block ends.
#[derive(Clone, Debug)]
pub(crate) enum End {
    Goto(BlockId),
    /// If floating-point operands are unordered, the condition counts as
    /// `unordered`. `profile`: the cells that count how often it holds and how often not.
    If { cond: Cond, x: Value, y: Value, unordered: bool, then: BlockId, otherwise: BlockId, profile: Option<(usize, usize)> },
    /// `cases` are sorted by key. `profile`: the first cell, for the default. Those of the
    /// cases follow.
    Switch { tag: Value, cases: Vec<(i32, BlockId)>, default: BlockId, profile: Option<usize> },
    Return(Option<Value>),
    Throw(Value),
    /// The interpreter goes on: there is something that isn't resolved yet.
    Deoptimize,
}

impl End {
    fn targets_mut(&mut self) -> Vec<&mut BlockId> {
        match self {
            End::Goto(to) => vec![to],
            End::If { then, otherwise, .. } => vec![then, otherwise],
            End::Switch { cases, default, .. } => cases.iter_mut().map(|c| &mut c.1).chain([default]).collect(),
            End::Return(_) | End::Throw(_) | End::Deoptimize => vec![],
        }
    }
    /// Each successor once.
    pub(crate) fn successors(&self) -> Vec<BlockId> {
        let mut all: Vec<_> = self.clone().targets_mut().into_iter().map(|b| *b).collect();
        let mut seen = fxhash::FxHashSet::default();
        all.retain(|&b| seen.insert(b));
        all
    }
    pub(crate) fn map_successors(&mut self, f: impl Fn(BlockId) -> BlockId) {
        for b in self.targets_mut() { *b = f(*b); }
    }
    pub(crate) fn operands_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        let (a, b) = match self {
            End::Goto(_) | End::Return(None) | End::Deoptimize => (None, None),
            End::If { x, y, .. } => (Some(x), Some(y)),
            End::Switch { tag: x, .. } | End::Return(Some(x)) | End::Throw(x) => (Some(x), None),
        };
        a.into_iter().chain(b)
    }
}

/// LIRGenerator::create_lookup_ranges: neighbouring keys with the same target,
/// without those of the default.
pub(crate) fn switch_ranges(cases: &[(i32, BlockId)], default: BlockId) -> Vec<(i32, i32, BlockId)> {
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

/// The locals and the operand stack (ValueStack). A long or double is one entry
/// of the stack; of its two locals the first has it.
#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    pub(crate) locals: Vec<Option<Value>>,
    pub(crate) stack: Vec<Value>,
}

impl State {
    pub(crate) fn get(&self, slot: StateSlot) -> Option<Value> {
        match slot { StateSlot::Local(i) => self.locals[i], StateSlot::Stack(i) => Some(self.stack[i]) }
    }
}

/// Index of a method being compiled in `Ir::scopes`: 0, or an inlined one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopeId(pub(crate) u32);

/// IRScope
#[derive(Copy, Clone, Debug)]
pub(crate) struct Scope {
    pub(crate) method: *const MethodInfo,
    pub(crate) caller: Option<CallerState>,
    /// Of a synchronized method: how many of its callers are synchronized too. That is
    /// the number of the slot with the object that it locks.
    pub(crate) lock: Option<usize>,
}

/// The call that an inlined method replaces, and the state that it returns to.
#[derive(Copy, Clone, Debug)]
pub(crate) struct CallerState { pub(crate) scope: ScopeId, pub(crate) bci: usize, pub(crate) state: StateId }

/// Index of a state in `Ir::states`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct StateId(pub(crate) u32);

/// The live locals and the operand stack that the interpreter goes on with.
#[derive(Clone, Debug)]
pub(crate) struct DeoptState {
    pub(crate) scope: ScopeId,
    pub(crate) state: State,
    pub(crate) kind: StateKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum StateKind {
    /// Before the bytecode, to execute it again.
    Before,
    /// Behind the bytecode, whose result is missing.
    After,
    /// For the handler of an exception that the bytecode throws: without a stack.
    Exception,
    /// In a call, whose method returns the result itself.
    Call,
}

#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub(crate) phis: Vec<Value>,
    pub(crate) instrs: Vec<Value>,
    pub(crate) end: End,
    pub(crate) end_scope: ScopeId,
    pub(crate) end_bci: usize,
    /// Jumps back, so it polls for a safepoint.
    pub(crate) polls: bool,
    /// The state at the end.
    pub(crate) exit: State,
    pub(crate) preds: Vec<BlockId>,
    pub(crate) critical_edge_split: bool,
    /// Of the end.
    pub(crate) end_handlers: Vec<ExceptionEdge>,
    pub(crate) end_state: Option<StateId>,
    /// The exception handlers that any part of the block can go to, each once.
    pub(crate) handlers: Vec<BlockId>,
    /// Of an exception handler: the states that it is entered with. No other block
    /// goes to it then.
    pub(crate) exception_states: Vec<State>,
    /// The blocks that have it as a handler.
    pub(crate) exception_preds: Vec<BlockId>,
    /// Of a loop header.
    pub(crate) loop_entry: Option<LoopEntry>,
}

/// Where the interpreter goes on if it is to run a loop from its start.
#[derive(Clone, Debug)]
pub(crate) struct LoopEntry {
    pub(crate) scope: ScopeId,
    pub(crate) bci: usize,
    pub(crate) live_locals: BitSet,
}

impl Block {
    /// All blocks that can come next.
    pub(crate) fn successors_and_handlers(&self) -> Vec<BlockId> {
        let mut all = self.end.successors();
        all.extend(&self.handlers);
        all
    }
}

/// By value: another one that takes its place, or itself.
pub(crate) struct Substitution(Vec<Value>);

impl Substitution {
    pub(crate) fn new(values: usize) -> Self { Substitution((0..values as u32).map(Value).collect()) }
    pub(crate) fn replace(&mut self, v: Value, by: Value) { self.0[v.idx()] = by; }
    /// Values that came later replace nothing.
    pub(crate) fn resolve(&mut self, v: Value) -> Value {
        if v.idx() >= self.0.len() { return v; }
        let mut root = v;
        while root.idx() < self.0.len() && self.0[root.idx()] != root { root = self.0[root.idx()]; }
        self.0[v.idx()] = root;
        root
    }
}

pub(crate) struct Ir {
    pub(crate) instrs: Vec<Instr>,
    /// The first has the parameters, or what the OSR buffer has, and no predecessors.
    pub(crate) blocks: Vec<Block>,
    pub(crate) states: Vec<DeoptState>,
    pub(crate) scopes: Vec<Scope>,
    pub(crate) dependencies: Vec<Dependency>,
    /// Those that LoadConstant loads from an address of theirs.
    pub(crate) objects: Vec<ObjectConstant>,
}

pub(crate) fn locks(scopes: &[Scope], scope: ScopeId) -> impl Iterator<Item = Option<usize>> + '_ {
    let get = |id: ScopeId| &scopes[id.0 as usize];
    std::iter::successors(Some(get(scope)), move |s| s.caller.map(|c| get(c.scope))).map(|s| s.lock)
}

impl Ir {
    /// A method and those that it is inlined in, with the bytecode where each is.
    pub(crate) fn positions(&self, scope: ScopeId, bci: usize) -> impl Iterator<Item = (*const MethodInfo, usize)> + '_ {
        std::iter::successors(Some((scope, bci)), |s| self.scopes[s.0.0 as usize].caller.map(|c| (c.scope, c.bci)))
            .map(|(scope, bci)| (self.scopes[scope.0 as usize].method, bci))
    }
    /// The most locks that inlined methods have at the same time.
    pub(crate) fn lock_count(&self) -> usize { self.scopes.iter().filter_map(|s| s.lock).max().map_or(0, |lock| lock + 1) }
    /// The locks of the same methods.
    pub(crate) fn locks(&self, scope: ScopeId) -> impl Iterator<Item = Option<usize>> + '_ { locks(&self.scopes, scope) }
    /// A state and those of the callers.
    pub(crate) fn nested_states(&self, id: Option<StateId>) -> impl Iterator<Item = &DeoptState> + '_ {
        let get = |id: StateId| &self.states[id.0 as usize];
        std::iter::successors(id.map(get), move |s| self.scopes[s.scope.0 as usize].caller.map(|c| get(c.state)))
    }
    pub(crate) fn state_values(&self, id: Option<StateId>) -> impl Iterator<Item = Value> + '_ {
        self.nested_states(id).flat_map(|s| s.state.locals.iter().flatten().chain(&s.state.stack).copied())
    }
    pub(crate) const ENTRY: BlockId = BlockId(0);

    pub(crate) fn block(&self, b: BlockId) -> &Block { &self.blocks[b.idx()] }
    pub(crate) fn instr(&self, v: Value) -> &Instr { &self.instrs[v.idx()] }

    /// The value of an exception handler's phi if it is entered with a state.
    pub(crate) fn exception_phi_operand(&self, phi: Value, state: usize) -> Value {
        let Node::Phi { block, slot } = self.instr(phi).node else { unreachable!("not a phi") };
        self.block(block).exception_states[state].get(slot).expect("a phi has an operand in each state")
    }
    fn phi_operands(&self, phi: Value) -> Vec<Value> {
        let Node::Phi { block, .. } = self.instr(phi).node else { unreachable!("not a phi") };
        let block = self.block(block);
        block.preds.iter().map(|&p| self.phi_operand(phi, p))
            .chain((0..block.exception_states.len()).map(|s| self.exception_phi_operand(phi, s))).collect()
    }

    /// The value of a phi if its block is entered from `pred`.
    pub(crate) fn phi_operand(&self, phi: Value, pred: BlockId) -> Value {
        let Node::Phi { slot, .. } = self.instr(phi).node else { unreachable!("not a phi") };
        self.block(pred).exit.get(slot).expect("a phi has an operand in each predecessor")
    }

    pub(crate) fn compute_predecessors(&mut self) {
        for b in &mut self.blocks { b.preds.clear(); b.exception_preds.clear(); }
        for i in 0..self.blocks.len() {
            for s in self.blocks[i].end.successors() { self.blocks[s.idx()].preds.push(BlockId(i as u32)); }
            for h in self.blocks[i].handlers.clone() { self.blocks[h.idx()].exception_preds.push(BlockId(i as u32)); }
        }
    }

    /// After blocks were dropped: only the states that exceptions still come with.
    fn drop_unused_exception_states(&mut self) {
        let states: Vec<_> = self.blocks.iter_mut().map(|b| std::mem::take(&mut b.exception_states)).collect();
        let mut new_index: Vec<Vec<Option<usize>>> = states.iter().map(|s| vec![None; s.len()]).collect();
        let mut kept: Vec<Vec<State>> = vec![vec![]; states.len()];
        let mut keep = |e: &mut ExceptionEdge| {
            let Some(h) = e.handler.map(BlockId::idx) else { return };
            e.state = *new_index[h][e.state].get_or_insert_with(|| {
                kept[h].push(states[h][e.state].clone());
                kept[h].len() - 1
            });
        };
        for block in &mut self.blocks {
            for v in &block.instrs { self.instrs[v.idx()].handlers.iter_mut().for_each(&mut keep); }
            block.end_handlers.iter_mut().for_each(&mut keep);
        }
        for (block, states) in self.blocks.iter_mut().zip(kept) { block.exception_states = states; }
    }

    /// IR::split_critical_edges: a block for each edge from a block with several
    /// successors to one with several predecessors, for the moves on the edge.
    pub(crate) fn split_critical_edges(&mut self) {
        for from in 0..self.blocks.len() {
            let successors = self.blocks[from].end.successors();
            if successors.len() < 2 { continue; }
            for to in successors {
                if self.block(to).preds.len() < 2 { continue; }
                let split = BlockId(self.blocks.len() as u32);
                self.blocks.push(Block {
                    phis: vec![],
                    instrs: vec![],
                    end: End::Goto(to),
                    end_scope: self.blocks[from].end_scope,
                    end_bci: self.blocks[from].end_bci,
                    polls: false,
                    exit: self.blocks[from].exit.clone(),
                    preds: vec![BlockId(from as u32)],
                    critical_edge_split: true,
                    end_handlers: vec![],
                    end_state: None,
                    handlers: vec![],
                    exception_states: vec![],
                    exception_preds: vec![],
                    loop_entry: None,
                });
                self.blocks[from].end.map_successors(|s| if s == to { split } else { s });
                for p in &mut self.blocks[to.idx()].preds { if p.idx() == from { *p = split; } }
            }
        }
    }

    /// PhiSimplifier: replace phis whose operands are all the same value or the
    /// phi itself.
    pub(crate) fn eliminate_redundant_phis(&mut self) {
        let mut replaced = Substitution::new(self.instrs.len());
        loop {
            let mut changed = false;
            for b in 0..self.blocks.len() {
                for phi in self.blocks[b].phis.clone() {
                    let mut only = None;
                    let same = self.phi_operands(phi).into_iter().all(|v| {
                        let v = replaced.resolve(v);
                        v == phi || *only.get_or_insert(v) == v
                    });
                    if let (true, Some(v)) = (same, only) {
                        replaced.replace(phi, v);
                        self.blocks[b].phis.retain(|&p| p != phi);
                        changed = true;
                    }
                }
            }
            if !changed { break; }
        }
        self.substitute(&mut replaced);
    }

    /// SubstitutionResolver
    pub(crate) fn substitute(&mut self, replaced: &mut Substitution) {
        for i in &mut self.instrs { for v in i.node.operands_mut() { *v = replaced.resolve(*v); } }
        let mut states: Vec<&mut State> = self.states.iter_mut().map(|s| &mut s.state).collect();
        for b in &mut self.blocks {
            for v in b.end.operands_mut() { *v = replaced.resolve(*v); }
            states.push(&mut b.exit);
            states.extend(&mut b.exception_states);
        }
        for v in states.into_iter().flat_map(|s| s.locals.iter_mut().flatten().chain(&mut s.stack)) { *v = replaced.resolve(*v); }
    }

    /// Of blocks with any numbers, those that can be reached.
    pub(crate) fn set_blocks(&mut self, mut blocks: Vec<Option<Block>>, entry: BlockId) {
        let mut new_ids = vec![None; blocks.len()];
        let mut work = vec![entry];
        self.blocks.clear();
        while let Some(b) = work.pop() {
            if new_ids[b.idx()].is_some() { continue; }
            let block = blocks[b.idx()].take().expect("a block that can be reached was built");
            work.extend(block.successors_and_handlers().iter().rev());
            new_ids[b.idx()] = Some(BlockId(self.blocks.len() as u32));
            self.blocks.push(block);
        }
        let new_id = |b: BlockId| new_ids[b.idx()].expect("successor of a block that was built");
        for block in &mut self.blocks {
            block.end.map_successors(new_id);
            for h in &mut block.handlers { *h = new_id(*h); }
            for e in &mut block.end_handlers { e.handler = e.handler.map(new_id); }
            for v in &block.instrs { for e in &mut self.instrs[v.idx()].handlers { e.handler = e.handler.map(new_id); } }
            for phi in &block.phis {
                let Node::Phi { block, .. } = &mut self.instrs[phi.idx()].node else { unreachable!("not a phi") };
                *block = new_id(*block);
            }
        }
        self.drop_unused_exception_states();
        self.compute_predecessors();
    }

    pub(crate) fn add_instr(&mut self, instr: Instr) -> Value {
        self.instrs.push(instr);
        Value(self.instrs.len() as u32 - 1)
    }
    pub(crate) fn add_state(&mut self, state: DeoptState) -> StateId {
        self.states.push(state);
        StateId(self.states.len() as u32 - 1)
    }

    /// Whether an instruction has to run even if nothing uses its value.
    fn is_pinned(&self, v: Value) -> bool {
        let instr = self.instr(v);
        match instr.node {
            Node::Const(_) | Node::Param(_) | Node::Phi { .. } | Node::Negate(_) | Node::Sqrt(_) | Node::CallLeaf { .. } | Node::Shift { .. } | Node::Convert { .. }
            | Node::Compare { .. } | Node::LoadConstant { .. } | Node::InstanceOf { .. } | Node::IsInstance { .. } | Node::LockedObject | Node::OsrLocal { .. } | Node::IfOp { .. }
            | Node::CurrentThread | Node::Appendix(_) => false,
            Node::Arith { .. } | Node::ArrayLength(_) | Node::LoadIndexed { .. } | Node::NullCheck(_) => instr.can_trap(&self.instrs),
            Node::LoadStatic { volatile, .. } => volatile,
            Node::LoadField { volatile, .. } => volatile || instr.can_trap(&self.instrs),
            Node::StoreField { .. } | Node::StoreStatic { .. } | Node::StoreIndexed { .. } | Node::NewInstance(_) | Node::NewArray { .. } | Node::CheckCast { .. } | Node::CheckReceiver { .. }
            | Node::NewMultiArray { .. } | Node::Invoke { .. } | Node::MonitorEnter(_) | Node::MonitorExit(_) | Node::SetLockedObject(_)
            | Node::ExceptionObject | Node::NullAssert(_) | Node::RangeCheckPredicate { .. } | Node::GetClass(_) | Node::RegisterFinalizer(_) | Node::ArrayCopy { .. }
            | Node::UnsafeGet { .. } | Node::UnsafePut { .. } | Node::CompareAndSet { .. } | Node::GetAndUpdate { .. }
            | Node::NotStaticField { .. } | Node::Fence { .. } | Node::ProfileCount { .. } | Node::ProfileType { .. } | Node::CountEvent { .. }
            | Node::LinkCallSite { .. } => true,
        }
    }

    /// The values that pinned instructions and the ends of blocks need, directly
    /// or not.
    pub(crate) fn used_values(&self) -> Vec<bool> {
        let mut used = vec![false; self.instrs.len()];
        let mut work: Vec<Value> = self.blocks.iter()
            .flat_map(|b| {
                let mut end = b.end.clone();
                let of_end: Vec<_> = end.operands_mut().map(|v| *v).collect();
                b.instrs.iter().copied().filter(|&v| self.is_pinned(v)).chain(of_end).chain(self.state_values(b.end_state))
            }).collect();
        while let Some(v) = work.pop() {
            if std::mem::replace(&mut used[v.idx()], true) { continue; }
            work.extend(self.state_values(self.instr(v).state));
            match self.instr(v).node.clone() {
                Node::Phi { .. } => work.extend(self.phi_operands(v)),
                mut node => work.extend(node.operands_mut().map(|v| *v)),
            }
        }
        used
    }
}
