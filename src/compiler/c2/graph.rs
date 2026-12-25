//! The ideal graph (share/opto/node.hpp): nodes with their inputs and their users, and
//! global value numbering of them (share/opto/phaseX.cpp).

use super::loops::CountedLoop;
use super::memory::MEMORY;
use super::types::{Kind, Lane, Type, WIDEN_MAX};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::intrinsics::{BitOp, Rounding, Update};
use crate::compiler::ci::call_site::CallTarget;
use crate::compiler::code::nmethod::{BoxCache, Resume};
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::Bailout;
use crate::runtime::types::{array_base_offset, ElemType};
use fxhash::FxHashMap as HashMap;
use smallvec::SmallVec;
use std::ops::Range;

#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct NodeId(pub(super) u32);

impl NodeId {
    /// An input that isn't there.
    pub(super) const NONE: NodeId = NodeId(u32::MAX);
    pub(super) fn idx(self) -> usize { self.0 as usize }
    pub(super) fn is_some(self) -> bool { self != Self::NONE }
}

impl Default for NodeId { fn default() -> Self { Self::NONE } }

impl std::fmt::Debug for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_some() { write!(f, "n{}", self.0) } else { write!(f, "_") }
    }
}

/// BoolTest
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Test { Eq, Ne, Lt, Ge, Gt, Le }

impl Test {
    /// The opposite, of floating-point values too: the result of their comparison is a number.
    pub(super) fn negate(self) -> Self {
        match self { Test::Eq => Test::Ne, Test::Ne => Test::Eq, Test::Lt => Test::Ge, Test::Ge => Test::Lt, Test::Gt => Test::Le, Test::Le => Test::Gt }
    }
    /// The same with the operands exchanged.
    pub(super) fn commute(self) -> Self {
        match self { Test::Lt => Test::Gt, Test::Gt => Test::Lt, Test::Le => Test::Ge, Test::Ge => Test::Le, t => t }
    }
    /// Of the result of a comparison.
    pub(super) fn holds(self, cc: i64) -> bool {
        match self { Test::Eq => cc == 0, Test::Ne => cc != 0, Test::Lt => cc < 0, Test::Ge => cc >= 0, Test::Gt => cc > 0, Test::Le => cc <= 0 }
    }
}

/// How a value is in memory (BasicType of a MemNode).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Cell {
    Bool,
    Byte,
    /// A byte that is loaded without its sign (LoadUB).
    UByte,
    Char,
    Short,
    Int,
    Long,
    Float,
    Double,
    /// A compressed reference: those in the heap.
    Narrow,
    /// Any other reference.
    Wide,
    Raw,
    /// So many elements of an array, from the first one on (LoadVector and StoreVector).
    Vector(Lane, u8),
}

impl Cell {
    pub(super) fn of(ty: ElemType) -> Self {
        match ty {
            ElemType::Boolean => Cell::Bool,
            ElemType::Byte => Cell::Byte,
            ElemType::Char => Cell::Char,
            ElemType::Short => Cell::Short,
            ElemType::Int => Cell::Int,
            ElemType::Long => Cell::Long,
            ElemType::Float => Cell::Float,
            ElemType::Double => Cell::Double,
            ElemType::Ref => Cell::Narrow,
        }
    }
    pub(super) fn kind(self) -> Kind {
        match self {
            Cell::Long => Kind::Long,
            Cell::Float => Kind::Float,
            Cell::Double => Kind::Double,
            Cell::Narrow | Cell::Wide => Kind::Ref,
            Cell::Raw => Kind::Raw,
            Cell::Vector(lane, count) => Kind::Vector(lane, count),
            _ => Kind::Int,
        }
    }
    pub(super) fn log2_size(self) -> u32 {
        match self { Cell::Bool | Cell::Byte | Cell::UByte => 0, Cell::Char | Cell::Short => 1, Cell::Int | Cell::Float | Cell::Narrow => 2,
            Cell::Vector(lane, count) => lane.log2_size() + count.ilog2(), _ => 3 }
    }
    /// What a load can give.
    pub(super) fn ty(self) -> Type {
        match self {
            Cell::Bool => Type::BOOL,
            Cell::Byte => Type::range(Kind::Int, -128, 127, 0),
            Cell::UByte => Type::range(Kind::Int, 0, 0xff, 0),
            Cell::Char => Type::range(Kind::Int, 0, 0xffff, 0),
            Cell::Short => Type::range(Kind::Int, -0x8000, 0x7fff, 0),
            _ => Type::any(self.kind()),
        }
    }
}

/// A part of the memory that other parts don't overlap (Compile::AliasType), as an index in
/// `Graph::aliases`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Alias(pub(super) u32);

impl Alias {
    /// AliasIdxBot
    pub(super) const ALL: Alias = Alias(0);
    /// What isn't seen by Java code (AliasIdxRaw).
    pub(super) const RAW: Alias = Alias(1);
    /// All parts that nothing stores to by themselves: only calls and the like change them.
    pub(super) const REST: Alias = Alias(u32::MAX);
    pub(super) fn overlaps(self, other: Alias) -> bool { self == other || self == Alias::ALL || other == Alias::ALL }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Place {
    All,
    Raw,
    /// By the class that declares it.
    Field { class: *const ClassFile, offset: u32 },
    /// Its address.
    Static(usize),
    /// Those of boolean arrays are bytes.
    Elements(Cell),
}

/// What comes out of a node with several results (ProjNode).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Out {
    Control,
    Memory,
    Value,
    /// CatchProj: where the nth of the call's handlers gets control.
    Handler(u32),
    /// The memory there. With one state for all ways behind a call, a load could go between
    /// it and the way (PhaseCFG::call_catch_cleanup moves those).
    HandlerMemory(u32),
}

/// MemBarNode: what it is there for. The compiler moves no access to memory across any of them.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Bar {
    /// MemBarCPUOrderNode: for the compiler only.
    Order,
    /// Fences that the program asks for: `is_full` if a store before it is also seen by others before a load behind it.
    Fence { is_full: bool },
    /// The first and second of the two around a volatile load or store.
    Before,
    After { is_store: bool },
}

/// Inputs come in this order, unless said otherwise: control, or none; and the operands.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Op {
    /// Removed.
    Dead,
    /// Keeps the ends of the method: returns, traps, and loops without an exit.
    Root,
    /// Where control starts.
    Start,
    /// The nth argument. Its input is the start.
    Param(u32),
    /// Con; its value is the declared type.
    Con,
    /// The condition of a branch to a trap before a loop, where checks can be put later. It
    /// holds.
    ParsePredicate,
    /// The paths that meet here, from input 1 on.
    Region,
    /// A region whose input 2 is a jump back.
    Loop,
    /// The region, and a value for each of its paths.
    Phi,
    /// Control and a condition.
    If,
    /// IfTrue and IfFalse
    IfProj(bool),
    /// Control, the memory, and the value if there is one.
    Return,
    /// Go on in the interpreter (a call of the uncommon trap): control, the memory, and the
    /// state.
    Trap,
    /// A poll in a loop: control, the memory, and the state. It is the control behind it.
    SafePoint,
    /// Control, the memory, the arguments, and the state. All of `Out` comes out of it.
    Call,
    /// Control and the memory, and both come out of it.
    MemBar(Bar),
    Proj(Out),
    /// CreateEx: the exception that a handler gets, whose control is the input.
    CaughtException,

    /// Control if it has to be below that, the memory, the object, or none, and the offset
    /// from it, or else the address.
    Load(Cell, Alias),
    /// The same with the control that it stays at, and the value behind them.
    Store(Cell, Alias),
    /// The state of all memory, and then for each alias from RAW on its own, if it is another.
    MergeMem,
    /// The class of an object, which isn't null: a load that needs no memory, as it always
    /// has the same.
    LoadKlass,
    /// The class at this depth among those that a class extends (Klass::_primary_supers), or null.
    LoadSuper(u8),
    /// SafePointScalarObject: an object that isn't there, in the state of the interpreter. The
    /// inputs behind the first are the values of its fields.
    ScalarObject,
    /// LoadRange: the same for the length of an array.
    ArrayLength,
    /// SubTypeCheck: an object that isn't null, and a class. Whether it is an instance: 0 or 1.
    IsInstance,

    Add(Kind),
    Sub(Kind),
    Mul(Kind),
    /// The upper half of the product of two longs.
    MulHi,
    /// The divisor of an integer isn't 0 if control is reached.
    Div(Kind),
    Rem(Kind),
    And(Kind),
    Or(Kind),
    Xor(Kind),
    Shl(Kind),
    /// RShift
    Shr(Kind),
    /// URShift
    Ushr(Kind),
    /// NegF and NegD
    Neg(Kind),
    /// AbsI and its like
    Abs(Kind),
    /// MinI and MinL
    Min(Kind),
    Max(Kind),
    /// CountLeadingZeros, PopCount and so on, of an int or a long. All but ReverseBytes are ints.
    Bits(BitOp, Kind),
    /// SqrtD
    Sqrt,
    /// RoundDoubleMode
    Round(Rounding),
    /// A C function of numbers, that has no effect (CallLeafNoFP).
    Math(usize),
    /// MoveF2I and its like: the same bits.
    Move(Kind, Kind),
    /// ThreadLocal: the JavaThread.
    Thread,
    /// ConvI2L and so on.
    Convert(Kind, Kind),
    /// CmpI and so on, and CmpL3 and its like: -1, 0 or 1; -1 if a value isn't a number.
    Cmp(Kind),
    CmpU(Kind),
    /// Of a comparison: 0 or 1.
    Bool(Test),
    /// CMove: a condition, the value if it is false, and that if it is true. No control.
    CMove(Kind),
    /// Of vectors, or what makes one.
    Vector(VectorOp),
    /// CastII and CastLL: the operand has the declared type if control is reached.
    Cast(Kind),
}

impl Op {
    /// Whether control goes on behind it.
    pub(super) fn is_cfg(self) -> bool {
        matches!(self, Op::Root | Op::Start | Op::Region | Op::Loop | Op::If | Op::IfProj(_) | Op::Return | Op::Trap | Op::SafePoint
            | Op::Call | Op::MemBar(_) | Op::Proj(Out::Control | Out::Handler(_)))
    }
    /// With the memory as an input, and an effect that stays where it is.
    pub(super) fn has_memory(self) -> bool { matches!(self, Op::Return | Op::Trap | Op::SafePoint | Op::Call | Op::MemBar(_)) }
    pub(super) fn is_region(self) -> bool { matches!(self, Op::Region | Op::Loop) }
    /// Whether equal ones can be one.
    fn is_shared(self) -> bool { !matches!(self, Op::ParsePredicate | Op::ScalarObject) && !self.is_cfg() }
    /// Commutative, with a constant on the right.
    pub(super) fn commutes(self) -> bool { matches!(self, Op::Add(_) | Op::Mul(_) | Op::MulHi | Op::Min(_) | Op::Max(_) | Op::And(_) | Op::Or(_) | Op::Xor(_)) }
}

/// What is done with each of the elements (vectornode.hpp). The declared type tells their kind.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum VectorOp {
    /// One value in all of them.
    Replicate,
    /// PopulateIndex: an int, and in each element so much more than in the one before.
    Index(i8),
    Add, Sub, Mul, Div, And, Or, Xor, Min, Max,
    Shl(u8), Shr(u8), Ushr(u8),
    Sqrt,
    /// VectorMaskCmp of ints and longs: an element is -1 where it is so, else 0.
    Equal, Greater,
    /// VectorBlend: a mask, the elements where it is 0, and those where it is -1.
    Blend,
    /// VectorCastX2X, from what the operand has. `signed`: of its bytes or shorts.
    Convert { signed: bool },
    /// The upper half of 32 bytes.
    Upper,
    /// By each two bits the int that goes there, of four.
    Shuffle(u8),
    /// The first element, as a value of its own.
    First,
}

/// JVMState: an activation whose values are among a node's inputs.
#[derive(Clone, Debug)]
pub(super) struct Activation {
    pub(super) method: *const MethodInfo,
    pub(super) bci: usize,
    pub(super) resume: Resume,
    /// The input with the object that a synchronized method has locked.
    pub(super) lock: Option<usize>,
    /// The inputs with the locals, and with the operand stack.
    pub(super) locals: Range<usize>,
    pub(super) stack: Range<usize>,
    /// And with what its bytecodes have locked, the last one last.
    pub(super) monitors: Range<usize>,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Callee {
    Java(CallTarget),
    Vm(VmCall),
    /// Allocate and AllocateArray, whose argument is the length.
    NewInstance(*const ClassFile),
    NewArray { class: *const ClassFile, is_zeroed: bool },
    MonitorEnter,
    MonitorExit,
    /// An array and a value: whether it can be stored there, or an exception.
    StoreCheck,
    /// System.arraycopy: the C function that does it for arrays that fit, or else the method.
    ArrayCopy(*const MethodInfo),
    /// An array, an index in it, another array and an index, and a count: elements that are
    /// there and that fit.
    CopyElements(Cell),
    /// AryEqNode: whether two arrays have the same elements, of so many bytes.
    ArraysEqual { log2_size: u8, can_be_null: bool },
    /// VectorizedHashCodeNode: of an array, an index, a count, and the hash of what is before it.
    ArrayHash(ElemType),
    /// A function of `simd_sort` or `scalar_sort`, for elements `offset` bytes behind the start of an array: that, the first
    /// index and the one behind the last, and to partition an array for the result and the pivots.
    Sort { function: usize, elem: ElemType, offset: i32 },
    /// A C function without arguments.
    Leaf(usize),
    /// Of the memory at an object, or null, and an offset: the value that is expected there, and
    /// the new one. Whether it was stored.
    CompareAndSet(Cell),
    /// The same with one value. What was there.
    GetAndUpdate(Cell, Update),
}

impl Callee {
    /// Nothing in it stops, or throws, so it has no state.
    /// Those that leave the memory as it is.
    pub(super) fn only_reads(self) -> bool { matches!(self, Callee::ArraysEqual { .. } | Callee::ArrayHash(_) | Callee::Leaf(_)) }
    pub(super) fn is_leaf(self) -> bool { matches!(self, Callee::CopyElements(_) | Callee::ArraysEqual { .. } | Callee::ArrayHash(_) | Callee::Sort { .. } | Callee::Leaf(_) | Callee::CompareAndSet(_) | Callee::GetAndUpdate(..)) }
}

#[derive(Clone, Debug)]
pub(super) struct CallData {
    pub(super) callee: Callee,
    /// The inputs with the arguments.
    pub(super) args: Range<usize>,
    /// As in `Extra::State`.
    pub(super) state: Vec<Activation>,
    /// By number of `Out::Handler`: the activation, counted from the innermost, and the bci.
    pub(super) handlers: Vec<(usize, usize)>,
    /// It doesn't always end with an exception.
    pub(super) returns: bool,
}

impl CallData {
    /// Control only goes on behind the call.
    pub(super) fn is_followed(&self) -> bool { self.returns && self.ways_to_handlers() == 0 }
    /// For WebAssembly there are none: the interpreter runs the handlers.
    pub(super) fn ways_to_handlers(&self) -> usize { if cfg!(target_family = "wasm") { 0 } else { self.handlers.len() } }
}

/// What only some nodes have.
#[derive(Clone, Debug, Default)]
pub(super) enum Extra {
    #[default]
    None,
    /// Of an If: how likely the condition is true, and how often it was evaluated
    /// (IfNode::_prob and _fcnt).
    Branch { probability: f32, count: f32 },
    /// The outermost activation first.
    State(Vec<Activation>),
    Trap(TrapReason, Vec<Activation>),
    Call(Box<CallData>),
    /// Of a Loop.
    Counted(CountedLoop),
    /// Of a Loop that partial peeling has done what it can for.
    Rotated,
    /// Of a Loop that doesn't count, and does so many iterations in one.
    Unrolled(u32),
    /// Of another Loop: so many invariant tests are decided before it.
    Unswitched(u8),
    /// Of a value that needs its control itself, not only the test there (LoadNode::Pinned).
    Pinned,
    Object(Box<ScalarObject>),
}

#[derive(Clone, Debug)]
pub(super) struct ScalarObject {
    pub(super) class: *const ClassFile,
    /// Of an array.
    pub(super) length: Option<usize>,
    /// By input, from the second: the number of the field in the layout, or of the element.
    /// The others are 0.
    pub(super) fields: Vec<usize>,
    /// Where a box is from if it is in there.
    pub(super) cache: Option<BoxCache>,
}

/// The inputs, or the users, of a node. Most have few of them, which need no memory of their own.
pub(super) type Edges = SmallVec<[NodeId; 4]>;

#[derive(Clone, Debug)]
pub(super) struct Node {
    pub(super) op: Op,
    pub(super) ins: Edges,
    /// The users, one entry for each input that is this node.
    pub(super) outs: Edges,
    /// All that it can ever be, as when it was made (bottom_type).
    pub(super) declared: Type,
    /// What is known by now.
    pub(super) ty: Type,
    pub(super) extra: Extra,
}

impl Node {
    pub(super) fn call(&self) -> &CallData { if let Extra::Call(c) = &self.extra { c } else { panic!("{:?} is no call", self.op) } }
    /// The frames that the interpreter goes on with from here.
    pub(super) fn activations(&self) -> &[Activation] {
        match &self.extra { Extra::Call(c) => &c.state, Extra::State(state) | Extra::Trap(_, state) => state, _ => &[] }
    }
}

/// The rules come to an end before a node of the graph as it was is looked at this often, on
/// average (K of PhaseIterGVN::optimize).
const MOST_STEPS_PER_NODE: usize = 1024;

type Key = (Op, Edges, Type, bool);

pub(super) struct Graph {
    pub(super) nodes: Vec<Node>,
    table: HashMap<Key, NodeId>,
    worklist: Vec<NodeId>,
    /// Where to take the next one from.
    worklist_hand: usize,
    is_listed: Vec<bool>,
    /// PhaseIterGVN, once the graph is complete: nodes can take another shape.
    pub(super) is_complete: bool,
    /// post_loop_opts_phase: no loop will be changed any more.
    pub(super) is_past_loops: bool,
    pub(super) root: NodeId,
    pub(super) start: NodeId,
    /// No value, and unreachable control.
    pub(super) top: NodeId,
    aliases: Vec<Place>,
    pub(super) box_caches: Vec<BoxCache>,
    /// Constant arrays whose elements never change once they have a value, and so many dimensions
    /// (TypeAry::_stable, stable_dimension).
    pub(super) stable_arrays: Vec<(usize, usize)>,
    /// The parts that have phis of their own, once the graph is complete.
    pub(super) stored: Vec<Alias>,
}

impl Graph {
    pub(super) fn new() -> Self {
        let mut g = Graph { nodes: vec![], table: HashMap::default(), worklist: vec![], worklist_hand: 0, is_listed: vec![], is_complete: false, is_past_loops: false, root: NodeId::NONE, start: NodeId::NONE, top: NodeId::NONE,
            aliases: vec![Place::All, Place::Raw], box_caches: vec![], stable_arrays: vec![], stored: vec![] };
        g.top = g.add(Op::Con, &[], Type::Top);
        g.root = g.add(Op::Root, &[], Type::Control);
        g.start = g.add(Op::Start, &[], Type::Control);
        g
    }

    /// Compile::find_alias_type
    pub(super) fn alias(&mut self, place: Place) -> Alias {
        let at = self.aliases.iter().position(|&p| p == place).unwrap_or_else(|| { self.aliases.push(place); self.aliases.len() - 1 });
        Alias(at as u32)
    }
    pub(super) fn place(&self, alias: Alias) -> Place { self.aliases[alias.0 as usize] }
    pub(super) fn elements(&mut self, cell: Cell) -> Alias { self.alias(Place::Elements(if cell == Cell::Bool { Cell::Byte } else { cell })) }

    pub(super) fn node(&self, n: NodeId) -> &Node { &self.nodes[n.idx()] }
    pub(super) fn op(&self, n: NodeId) -> Op { if n.is_some() { self.nodes[n.idx()].op } else { Op::Dead } }
    pub(super) fn ty(&self, n: NodeId) -> Type { if n.is_some() { self.nodes[n.idx()].ty } else { Type::Top } }
    pub(super) fn input(&self, n: NodeId, i: usize) -> NodeId { self.nodes[n.idx()].ins.get(i).copied().unwrap_or(NodeId::NONE) }
    pub(super) fn outs(&self, n: NodeId) -> &[NodeId] { &self.nodes[n.idx()].outs }
    pub(super) fn constant(&self, n: NodeId) -> Option<i64> { self.ty(n).as_integer() }
    /// outcnt() == 1
    pub(super) fn has_one_user(&self, n: NodeId) -> bool { self.outs(n).len() == 1 }

    /// A new node, as it is.
    pub(super) fn add(&mut self, op: Op, ins: &[NodeId], declared: Type) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node { op, ins: Edges::from_slice(ins), outs: Edges::new(), declared, ty: declared, extra: Extra::None });
        self.is_listed.push(false);
        for &i in ins { if i.is_some() { self.nodes[i.idx()].outs.push(id); } }
        id
    }

    /// A node of the finished graph, which may exist already. The rules see it later.
    pub(super) fn add_shared(&mut self, op: Op, ins: &[NodeId], declared: Type) -> NodeId {
        let n = self.add(op, ins, declared);
        let same = self.find_or_insert(n);
        if same == n { self.enqueue(n); } else { self.remove(n); }
        same
    }

    /// The node for this, which may exist already or be a simpler one: `phase->transform(new ..)`.
    pub(super) fn make(&mut self, op: Op, ins: &[NodeId], declared: Type) -> NodeId {
        let n = self.add(op, ins, declared);
        self.transform(n)
    }
    pub(super) fn con(&mut self, ty: Type) -> NodeId { if ty == Type::Top { self.top } else { self.make(Op::Con, &[], ty) } }
    pub(super) fn int(&mut self, v: i32) -> NodeId { self.con(Type::int(v)) }
    /// An int or a long.
    pub(super) fn integer(&mut self, num: Kind, v: i64) -> NodeId { self.con(Type::integer(num, num.wrap(v))) }
    /// Node::uncast: the value itself, without what checks have told of it.
    pub(super) fn uncast(&self, mut v: NodeId) -> NodeId {
        while matches!(self.op(v), Op::Cast(_)) && self.ty(self.input(v, 1)).kind() == self.ty(v).kind() { v = self.input(v, 1); }
        v
    }
    /// proj_out_or_null
    pub(super) fn projection(&self, n: NodeId, out: Out) -> Option<NodeId> { self.outs(n).iter().copied().find(|&o| self.op(o) == Op::Proj(out)) }
    pub(super) fn projection_of_branch(&self, branch: NodeId, which: bool) -> Option<NodeId> { self.outs(branch).iter().copied().find(|&o| self.op(o) == Op::IfProj(which)) }
    /// The state of a part of the memory in `memory` (MergeMemNode::memory_at).
    pub(super) fn memory_at(&self, memory: NodeId, alias: Alias) -> NodeId {
        if self.op(memory) != Op::MergeMem { return memory; }
        Some(self.input(memory, 1 + alias.0 as usize)).filter(|m| m.is_some()).unwrap_or(self.input(memory, 1))
    }
    /// `memory` with another state of one part (GraphKit::set_memory).
    pub(super) fn with_memory(&mut self, memory: NodeId, alias: Alias, state: NodeId) -> NodeId {
        let mut ins = if self.op(memory) == Op::MergeMem { self.node(memory).ins.clone() } else { Edges::from_slice(&[NodeId::NONE, memory]) };
        let at = 1 + alias.0 as usize;
        ins.resize(ins.len().max(at + 1), NodeId::NONE);
        ins[at] = state;
        self.make(Op::MergeMem, &ins, Type::Memory(Alias::ALL))
    }
    /// The offset of the element of an array at `index`, which is in its bounds
    /// (GraphKit::array_element_address).
    pub(super) fn element_offset(&mut self, index: NodeId, cell: Cell) -> NodeId {
        let index = self.make(Op::Convert(Kind::Int, Kind::Long), &[NodeId::NONE, index], Type::range(Kind::Long, 0, i32::MAX as i64 - 1, 0));
        let (count, base) = (self.int(cell.log2_size() as i32), self.integer(Kind::Long, array_base_offset(cell.log2_size() as usize) as i64));
        let scaled = self.math(Op::Shl(Kind::Long), Kind::Long, &[index, count]);
        self.math(Op::Add(Kind::Long), Kind::Long, &[scaled, base])
    }
    /// An operation without control on numbers that has one of them as its result.
    pub(super) fn math(&mut self, op: Op, num: Kind, operands: &[NodeId]) -> NodeId {
        let ins: Vec<_> = std::iter::once(NodeId::NONE).chain(operands.iter().copied()).collect();
        // ConvI2LNode's TypeLong::INT.
        let ty = if op == Op::Convert(Kind::Int, Kind::Long) { Type::range(num, i32::MIN as i64, i32::MAX as i64, WIDEN_MAX) } else { Type::any(num) };
        self.make(op, &ins, ty)
    }

    pub(super) fn set_input(&mut self, n: NodeId, i: usize, to: NodeId) {
        let old = std::mem::replace(&mut self.nodes[n.idx()].ins[i], to);
        if old == to { return; }
        if to.is_some() { self.nodes[to.idx()].outs.push(n); }
        if old.is_some() { self.remove_user(old, n); }
    }
    pub(super) fn add_input(&mut self, n: NodeId, to: NodeId) {
        self.nodes[n.idx()].ins.push(to);
        if to.is_some() { self.nodes[to.idx()].outs.push(n); }
    }
    /// The inputs behind it move up.
    pub(super) fn delete_input(&mut self, n: NodeId, i: usize) {
        let old = self.nodes[n.idx()].ins.remove(i);
        if old.is_some() { self.remove_user(old, n); }
    }
    fn remove_user(&mut self, of: NodeId, user: NodeId) {
        let outs = &mut self.nodes[of.idx()].outs;
        let at = outs.iter().position(|&o| o == user).expect("a user of its input");
        outs.swap_remove(at);
        if !self.is_complete { return; }
        // Node::has_special_unique_user: now a store behind it may make it superfluous.
        if let (Op::Store(..), &[last]) = (self.op(of), self.outs(of)) {
            if matches!(self.op(last), Op::Store(..)) && self.input(last, MEMORY) == of { self.enqueue(last); }
        }
        self.enqueue(of);
    }
    pub(super) fn swap_operands(&mut self, n: NodeId) { self.nodes[n.idx()].ins.swap(1, 2); }

    fn key(&self, n: NodeId) -> Key { let n = self.node(n); (n.op, n.ins.clone(), n.declared, matches!(n.extra, Extra::Pinned)) }
    /// Before a node that others may have found is changed.
    pub(super) fn forget(&mut self, n: NodeId) {
        let key = self.key(n);
        if self.table.get(&key) == Some(&n) { self.table.remove(&key); }
    }
    /// hash_find_insert
    fn find_or_insert(&mut self, n: NodeId) -> NodeId {
        if !self.op(n).is_shared() { return n; }
        *self.table.entry(self.key(n)).or_insert(n)
    }

    pub(super) fn enqueue(&mut self, n: NodeId) {
        if self.op(n) != Op::Dead && !std::mem::replace(&mut self.is_listed[n.idx()], true) { self.worklist.push(n); }
    }
    /// Unique_Node_List::pop: each one gets its turn. If the last one came first, each value in
    /// a chain of values that are used twice would be looked at twice as often as the one before.
    fn dequeue(&mut self) -> Option<NodeId> {
        if self.worklist_hand >= self.worklist.len() { self.worklist_hand = 0; }
        if self.worklist.is_empty() { return None; }
        let n = self.worklist.swap_remove(self.worklist_hand);
        if !self.worklist.is_empty() { self.worklist_hand += 1; }
        self.is_listed[n.idx()] = false;
        Some(n)
    }
    fn enqueue_users(&mut self, n: NodeId) {
        for i in 0..self.outs(n).len() {
            let user = self.outs(n)[i];
            self.enqueue(user);
            // add_users_of_use_to_worklist: rules look at more than the direct inputs.
            let looks_through = matches!(self.op(user), Op::Cmp(_) | Op::CmpU(_) | Op::Bool(_) | Op::If | Op::Region | Op::Loop | Op::Cast(_)
                | Op::MergeMem | Op::Phi | Op::Store(..) | Op::Call | Op::Proj(_) | Op::LoadKlass | Op::Add(_) | Op::Sub(_) | Op::Shl(_) | Op::And(_) | Op::Convert(..));
            if looks_through { for j in 0..self.outs(user).len() { let u = self.outs(user)[j]; self.enqueue(u); } }
        }
    }

    /// PhaseGVN::transform for a node that nothing uses yet, or PhaseIterGVN::transform_old.
    pub(super) fn transform(&mut self, n: NodeId) -> NodeId {
        self.forget(n);
        while let Some(better) = self.ideal(n) {
            if self.is_complete { self.enqueue_users(n); }
            if better == n { continue; }
            // It has been transformed when it was made. It may be a phi of a loop that is still
            // being parsed.
            self.replace(n, better);
            if self.is_complete { self.enqueue(better); }
            return better;
        }
        let ty = self.value(n);
        debug_assert!(ty.is_within(self.node(n).declared) || ty == Type::Top, "{:?} of {:?}", ty, self.node(n));
        if self.node(n).ty != ty {
            self.nodes[n.idx()].ty = ty;
            if self.is_complete { self.enqueue_users(n); }
        }
        let same = if ty == Type::Top && !matches!(self.op(n), Op::Root | Op::Start) && n != self.top { self.top }
            else if ty.is_constant() && self.op(n) != Op::Con { self.con(ty) }
            else {
                match self.identity(n) { same if same != n => same, _ => self.find_or_insert(n) }
            };
        if same != n {
            if self.is_complete { self.enqueue_users(n); }
            self.replace(n, same);
        }
        same
    }

    /// subsume_node: the users of `old` use `new`, and it goes away.
    pub(super) fn replace(&mut self, old: NodeId, new: NodeId) {
        debug_assert!(old != new);
        while let Some(&user) = self.outs(old).last() {
            self.forget(user);
            for i in 0..self.nodes[user.idx()].ins.len() {
                if self.nodes[user.idx()].ins[i] == old {
                    self.nodes[user.idx()].ins[i] = new;
                    self.nodes[new.idx()].outs.push(user);
                }
            }
            self.nodes[old.idx()].outs.retain(|o| *o != user);
            if self.is_complete { self.enqueue(user); }
        }
        self.remove(old);
    }

    /// remove_dead_node, if it has no users. Its inputs may have none either then, or not yet:
    /// the worklist will tell.
    pub(super) fn remove(&mut self, n: NodeId) {
        if !self.outs(n).is_empty() || [self.top, self.root, self.start].contains(&n) { return; }
        self.forget(n);
        let ins = std::mem::take(&mut self.nodes[n.idx()].ins);
        // split_if and conditional moves need a region without other phis.
        if self.op(n) == Op::Phi && self.is_complete {
            let region = ins[0];
            for i in 0..self.outs(region).len() { let user = self.outs(region)[i]; if self.op(user) == Op::If { self.enqueue(user); } }
        }
        (self.nodes[n.idx()].op, self.nodes[n.idx()].extra) = (Op::Dead, Extra::None);
        for i in ins { if i.is_some() { self.remove_user(i, n); } }
    }

    /// PhaseIterGVN::optimize: until no rule applies any more.
    pub(super) fn optimize(&mut self) -> Result<(), Bailout> {
        self.split_memory_phis();
        self.is_complete = true;
        for n in (0..self.nodes.len() as u32).map(NodeId) { self.enqueue(n); }
        self.optimize_changed()
    }
    /// Compile::process_for_post_loop_opts_igvn
    pub(super) fn finish_loops(&mut self) -> Result<(), Bailout> {
        self.is_past_loops = true;
        for n in (0..self.nodes.len() as u32).map(NodeId) { if matches!(self.op(n), Op::Convert(Kind::Int, Kind::Long) | Op::IsInstance) { self.enqueue(n); } }
        self.optimize_changed()
    }
    pub(super) fn optimize_changed(&mut self) -> Result<(), Bailout> {
        let most = MOST_STEPS_PER_NODE * self.nodes.len() + 1000;
        let mut steps = 0;
        let mut last = std::collections::VecDeque::new();
        while let Some(n) = self.dequeue() {
            steps += 1;
            if steps > most {
                debug_assert!(false, "rules undo each other: {last:#?}");
                return Err("infinite loop of rules");
            }
            if cfg!(debug_assertions) {
                last.push_back((n, self.node(n).clone()));
                if last.len() > 12 { last.pop_front(); }
            }
            if self.op(n) == Op::Dead { continue; }
            if self.outs(n).is_empty() && !matches!(self.op(n), Op::Root | Op::Start) { self.remove(n); continue; }
            self.transform(n);
        }
        Ok(())
    }

    /// PhaseRemoveUseless: what the root doesn't reach, like loops of nodes that use each other.
    pub(super) fn remove_useless(&mut self) {
        let mut is_useful = vec![false; self.nodes.len()];
        let mut todo = vec![self.root, self.start, self.top];
        while let Some(n) = todo.pop() {
            if !n.is_some() || std::mem::replace(&mut is_useful[n.idx()], true) { continue; }
            todo.extend(&self.node(n).ins);
        }
        for n in (0..self.nodes.len() as u32).map(NodeId) {
            if is_useful[n.idx()] { self.nodes[n.idx()].outs.retain(|o| is_useful[o.idx()]); continue; }
            self.forget(n);
        }
        for (node, _) in self.nodes.iter_mut().zip(is_useful).filter(|(_, useful)| !useful) {
            (node.op, node.extra) = (Op::Dead, Extra::None);
            node.ins.clear();
            node.outs.clear();
        }
    }

    /// The nodes that are there, with their inputs (Node::dump).
    #[cfg(any(test, debug_assertions))]
    pub(super) fn dump(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for (i, n) in self.nodes.iter().enumerate().filter(|(_, n)| n.op != Op::Dead) {
            let _ = writeln!(s, "  n{i} {:?} {:?} -> {:?} : {:?}", n.op, n.ins, n.outs, n.ty);
        }
        s
    }

    /// Each edge is known at both ends (verify_graph_edges), a branch has both ways, and a phi a
    /// value for each path.
    #[cfg(debug_assertions)]
    pub(super) fn verify(&self) {
        let mut edges: HashMap<(NodeId, NodeId), i32> = HashMap::default();
        for (i, n) in self.nodes.iter().enumerate() {
            let id = NodeId(i as u32);
            for &j in n.ins.iter().filter(|j| j.is_some()) {
                assert!(self.op(j) != Op::Dead, "{id:?} {:?} uses {j:?}, which is dead\n{}", n.op, self.dump());
                *edges.entry((j, id)).or_default() += 1;
            }
            if n.op == Op::If { for way in [true, false] { assert!(self.projection_of_branch(id, way).is_some(), "{id:?} goes one way only\n{}", self.dump()); } }
            if n.op == Op::Phi { assert!(n.ins.len() == self.node(n.ins[0]).ins.len(), "{id:?} has other paths than its region\n{}", self.dump()); }
            for &o in &n.outs { *edges.entry((id, o)).or_default() -= 1; }
        }
        for (edge, balance) in edges { assert!(balance == 0, "edge {edge:?}\n{}", self.dump()); }
    }
    #[cfg(not(debug_assertions))]
    pub(super) fn verify(&self) {}
}
