//! From HIR to WebAssembly. What a frame looks like is in `runtime::stubs`.
//!
//! WebAssembly has blocks and loops instead of jumps. They come from the dominator tree, as in Ramsey,
//! "Beyond Relooper: Recursive Translation of Unstructured Control Flow to Structured
//! Control Flow": a block with several predecessors is behind the end of a WebAssembly
//! block around everything that goes to it, inside its dominator.

use super::block_order::BlockOrder;
use super::dominators::Dominators;
use super::ir::*;
use super::wasm_liveness::{val_type, Call, Liveness};
use crate::class_loader::class_file::{CachedMethodCode, CallSiteLink, ClassFile, ResolvedCallSite, PRIMARY_SUPER_LIMIT, STATIC_FIELD_OFFSET_BASE};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::wasm::{Access, Atomic, Function, Local, Module, Op, Truncate, ValType};
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::ci::intrinsics::Update;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::code::cache::{reserve_code, MAX_CALLS};
use crate::compiler::code::nmethod::{CompiledCode, DebugInfo, FrameState, Resume, ValueSource};
use crate::compiler::runtime::dispatch::{InterfaceMethods, Selector, ITABLE_OFFSET, VTABLE_OFFSET};
use crate::compiler::runtime::frames::CompiledState;
use crate::compiler::runtime::stubs::{self, argument_words, MachineState, RESULT_OFFSET};
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::runtime::Environment;
use crate::compiler::{Bailout, FROM_COMPILED_ENTRY_OFFSET};
use crate::runtime::arena::{Tlab, INSTANCE_HEADER_SLOTS};
use crate::runtime::cardtable::{byte_map_base, CARD_SHIFT, DIRTY};
use crate::runtime::{arraycopy::generic_arraycopy, compressed_oops, jvm::JavaThread};
use crate::runtime::types::{ElemType, FieldRef, Oop, Slot};
use fxhash::FxHashMap as HashMap;
use std::mem::{offset_of, size_of};

// The parameters of each function; then the arguments.
const THREAD: Local = 0;
/// Where the caller's frame starts, without its return address.
const CALLER: Local = 1;
const FIRST_ARGUMENT: Local = 2;

const KLASS: u32 = offset_of!(Oop, klass) as u32;
const ARRAY_LENGTH: u32 = offset_of!(Oop, len) as u32;
const SUPER_DEPTH: u32 = offset_of!(ClassFile, super_depth) as u32;
const PRIMARY_SUPERS: u32 = offset_of!(ClassFile, primary_supers) as u32;
const SECONDARY_SUPER_CACHE: u32 = offset_of!(ClassFile, secondary_super_cache) as u32;
const TLAB_TOP: u32 = (offset_of!(JavaThread, tlab) + offset_of!(Tlab, top)) as u32;
const TLAB_END: u32 = (offset_of!(JavaThread, tlab) + offset_of!(Tlab, end)) as u32;
const THREAD_OBJECT: u32 = offset_of!(JavaThread, thread_obj) as u32;
const MACHINE_STATE: usize = offset_of!(JavaThread, compiled) + offset_of!(CompiledState, machine);
const ENTRIES: u32 = (MACHINE_STATE + offset_of!(MachineState, entries)) as u32;
const STACK_LIMIT: u32 = (MACHINE_STATE + offset_of!(MachineState, stack_limit)) as u32;
const INSTANCE_HEADER_BYTES: u32 = (INSTANCE_HEADER_SLOTS * size_of::<Slot>()) as u32;
/// Clear up to this many bytes one word at a time.
const UNROLLED_CLEAR: u32 = 96;

/// The local `frame` is this many bytes below the frame, where the return address of its calls is in
/// the second half.
const RETURN_ADDRESS_WORD: u32 = 8;
const RETURN_ADDRESS: u32 = 4;
/// What the browser needs for a function, and for each local variable of it.
const FUNCTION_BYTES: usize = 64;
const LOCAL_BYTES: usize = 8;
const MAX_FRAME: usize = 12 << 10;
/// Methods with more take too much of the compiler thread's stack.
const MAX_BLOCKS: usize = 1500;

// Addresses in a method's code that aren't those of calls.
const UNWIND: usize = 0;
const DEOPTIMIZATION: usize = 1;
const FIRST_CALL: usize = 2;

/// What is open around the code that comes next.
#[derive(Copy, Clone, PartialEq)]
enum Around {
    Loop(BlockId),
    /// A WebAssembly block that this one is behind.
    Before(BlockId),
    If,
}

enum Step {
    /// A block with all that it dominates.
    Tree(BlockId),
    /// The same, without those behind it that others go to as well, but for these.
    Within(BlockId, Vec<BlockId>),
    /// An edge to a block.
    Branch(BlockId),
    Else,
    End,
}

/// Of a place that calls something.
struct Info<'a> {
    scope: ScopeId,
    bci: usize,
    handlers: &'a [ExceptionEdge],
    state: Option<StateId>,
    after: Resume,
    /// The references that are needed behind it, if a collection can happen.
    live: Vec<Value>,
    deoptimizes: bool,
}

/// Of a call that was added.
struct CallPlace {
    return_address: usize,
    /// The other values of the state, and the slot for each once the interpreter goes on.
    values: Vec<(Value, usize)>,
    /// The references of the state and those in `Info::live`.
    references: Vec<Value>,
}

/// An argument for the VM.
#[derive(Copy, Clone)]
enum Argument { Value(Value), Number(usize) }

struct Generator<'a> {
    ir: &'a Ir,
    env: &'a Environment,
    dominators: Dominators,
    live: Liveness,
    /// By block: its place in the order.
    number: Vec<usize>,
    module: Module,
    f: Function,
    result: BasicType,
    /// The address of the code.
    begin: usize,
    /// By index in `Liveness::locals`.
    locals: Vec<Local>,
    frame: Local,
    entries: Local,
    temps: [Local; 3],
    long_temp: Local,
    first_lock: usize,
    original_pc: usize,
    /// The first of the slots for `CallPlace::values`.
    first_value: usize,
    slots: usize,
    /// The references whose local is right.
    valid: BitSet,
    around: Vec<Around>,
    steps: Vec<Step>,
    debug_info: Vec<DebugInfo>,
    calls_methods: bool,
    /// By signature: the function that calls a method without linked code.
    callers: HashMap<Signature, u32>,
    failure: Option<Bailout>,
}

/// The code, without the way over LIR: the browser allocates the registers.
pub(super) fn generate(method: &MethodInfo, osr_bci: Option<usize>, ir: Ir, order: &BlockOrder, env: &Environment) -> Result<CompiledCode, Bailout> {
    if ir.blocks.len() > MAX_BLOCKS { return Err("too many blocks"); }
    let signature = Signature::of_code(method, osr_bci);
    let dominators = Dominators::compute(&ir, order);
    let mut number = vec![0; ir.blocks.len()];
    for (i, b) in order.order.iter().enumerate() { number[b.idx()] = i; }
    for &b in &order.order {
        if ir.block(b).end.successors().into_iter().any(|s| number[s.idx()] <= number[b.idx()] && !dominators.dominates(s, b)) { return Err("irreducible loop"); }
    }
    let live = Liveness::compute(&ir, order);
    let mut module = Module::default();
    let (body, entry) = (module.declare(), module.declare());
    let ty = function_type(&mut module, &signature);
    let mut f = module.function(ty);
    let locals = live.locals.iter().map(|&ty| f.new_local(ty)).collect();
    let [frame, entries, temp0, temp1, temp2] = std::array::from_fn(|_| f.new_local(ValType::I32));
    let long_temp = f.new_local(ValType::I64);
    let first_lock = live.slots;
    let original_pc = first_lock + ir.lock_count();
    let mut g = Generator { ir: &ir, env, dominators, valid: BitSet::new(ir.instrs.len()), live, number, module, f, result: signature.result, begin: reserve_code()?, locals, frame, entries,
        temps: [temp0, temp1, temp2], long_temp, first_lock, original_pc, first_value: original_pc + 1, slots: original_pc + 1, around: vec![], steps: vec![], debug_info: vec![],
        calls_methods: false, callers: HashMap::default(), failure: None };
    g.run();
    g.f.op(Op::Unreachable);
    let frame_size = g.prologue(osr_bci.is_none().then_some(method), &signature);
    if let Some(reason) = g.failure { return Err(reason); }
    if frame_size > MAX_FRAME { return Err("a frame that is too large"); }
    if g.debug_info.len() > MAX_CALLS - FIRST_CALL { return Err("too many calls"); }
    g.entry_for_interpreter(body, entry, &signature);

    let Generator { mut module, f, debug_info, begin, original_pc, live, .. } = g;
    module.define(body, f);
    let is_loaded = |address| ir.blocks.iter().flat_map(|b| &b.instrs).any(|v| live.used[v.idx()] && ir.instr(*v).node == Node::LoadConstant { address });
    let objects = ir.objects.iter().map(|o| is_loaded(o.address())).collect::<Vec<_>>().into_iter().zip(ir.objects).filter(|(is, _)| *is).map(|(_, o)| o).collect();
    // SAFETY: the holder outlives its method.
    let name = format!("{}.{}", unsafe { &*method.holder() }.get_name(), method.get_name());
    Ok(CompiledCode { code: module.finish(&name, 2), begin, debug_info, frame_size, unwind: UNWIND, deoptimization: DEOPTIMIZATION, original_pc: 8 * original_pc, dependencies: ir.dependencies, objects })
}

fn function_type(module: &mut Module, signature: &Signature) -> u32 {
    let params: Vec<_> = [ValType::I32; 2].into_iter().chain(signature.params.iter().filter_map(|&p| val_type(p))).collect();
    module.ty(&params, val_type(signature.result))
}

/// From the bits of a slot to a value.
fn from_bits(f: &mut Function, ty: BasicType) {
    f.ops(match ty {
        BasicType::Int | BasicType::Object => &[Op::I32WrapI64],
        BasicType::Long => &[],
        BasicType::Float => &[Op::I32WrapI64, Op::F32ReinterpretI32],
        BasicType::Double => &[Op::F64ReinterpretI64],
        BasicType::Void => &[Op::Drop],
    });
}
fn to_bits(f: &mut Function, ty: BasicType) {
    match ty {
        BasicType::Int | BasicType::Object => f.op(Op::I64ExtendI32U),
        BasicType::Long => {}
        BasicType::Float => f.ops(&[Op::I32ReinterpretF32, Op::I64ExtendI32U]),
        BasicType::Double => f.op(Op::I64ReinterpretF64),
        BasicType::Void => f.i64(0),
    }
}

fn slot_offset(slot: usize) -> u32 { RETURN_ADDRESS_WORD + 8 * slot as u32 }

impl Generator<'_> {
    /// The frame, once it is known what is in it. `method`: None for on-stack replacement, whose
    /// caller has made sure that there is room. Bytes from the frame to the return address.
    fn prologue(&mut self, method: Option<&MethodInfo>, signature: &Signature) -> usize {
        let estimate = (FUNCTION_BYTES + LOCAL_BYTES * self.f.local_count()).div_ceil(8);
        let slots = self.slots.max(estimate);
        let body = self.f.take_code();
        if !self.debug_info.is_empty() {
            self.f.get(CALLER);
            self.f.i32(8 * slots as i32 + RETURN_ADDRESS_WORD as i32);
            self.f.op(Op::I32Sub);
            self.f.set(self.frame);
        }
        if self.calls_methods {
            if let Some(method) = method {
                self.f.get(self.frame);
                self.f.get(THREAD);
                self.f.access(Access::I32Load, STACK_LIMIT);
                self.f.op(Op::I32LtU);
                self.f.if_();
                for i in 0..FIRST_ARGUMENT + signature.params.len() as u32 { self.f.get(i); }
                self.f.address(std::ptr::from_ref(method) as usize);
                let caller = self.caller(signature);
                self.f.call(caller);
                self.f.ops(&[Op::Return, Op::End]);
            }
            self.f.get(THREAD);
            self.f.access(Access::I32Load, ENTRIES);
            self.f.set(self.entries);
        }
        self.f.append_code(body);
        8 * slots + RETURN_ADDRESS as usize
    }

    /// The function that Rust code calls, with the arguments in memory: (thread, caller, arguments) -> bits.
    fn entry_for_interpreter(&mut self, body: u32, entry: u32, signature: &Signature) {
        let ty = self.module.ty(&[ValType::I32; 3], Some(ValType::I64));
        let mut f = self.module.function(ty);
        f.get(THREAD);
        f.get(CALLER);
        let mut slot = 0;
        for &param in &signature.params {
            f.get(FIRST_ARGUMENT);
            f.access(Access::I64Load, 8 * slot);
            from_bits(&mut f, param);
            slot += param.size() as u32;
        }
        f.call(body);
        to_bits(&mut f, signature.result);
        self.module.define(entry, f);
    }

    /// The function that calls a method without linked code: (thread, caller, arguments, method).
    fn caller(&mut self, signature: &Signature) -> u32 {
        if let Some(&known) = self.callers.get(signature) { return known; }
        let params: Vec<_> = [ValType::I32; 2].into_iter().chain(signature.params.iter().filter_map(|&p| val_type(p))).chain([ValType::I32]).collect();
        let ty = self.module.ty(&params, val_type(signature.result));
        let mut f = self.module.function(ty);
        let args = f.new_local(ValType::I32);
        f.get(CALLER);
        f.i32(8 * signature.params.iter().map(|p| p.size() as i32).sum::<i32>());
        f.op(Op::I32Sub);
        f.set(args);
        let mut slot = 0;
        for (i, &param) in signature.params.iter().enumerate() {
            f.get(args);
            f.get(FIRST_ARGUMENT + i as u32);
            to_bits(&mut f, param);
            f.access(Access::I64Store, 8 * slot);
            slot += param.size() as u32;
        }
        f.get(THREAD);
        f.get(CALLER);
        f.i32(RETURN_ADDRESS_WORD as i32);
        f.op(Op::I32Add);
        f.get(params.len() as u32 - 1);
        f.get(args);
        f.address(stubs::call_from_compiled_code as usize);
        let of_stub = self.module.ty(&[ValType::I32; 4], Some(ValType::I64));
        f.call_indirect(of_stub);
        from_bits(&mut f, signature.result);
        let index = self.module.declare();
        self.module.define(index, f);
        self.callers.insert(signature.clone(), index);
        index
    }

    // Control flow.

    fn is_loop_header(&self, b: BlockId) -> bool { self.ir.block(b).preds.iter().any(|p| self.number[p.idx()] >= self.number[b.idx()]) }

    /// Whether more than one edge that doesn't go back comes to it, or one from a switch, which can't
    /// have code for its targets in between.
    fn is_behind(&self, b: BlockId) -> bool {
        let forward = || self.ir.block(b).preds.iter().filter(|p| self.number[p.idx()] < self.number[b.idx()]);
        forward().count() > 1 || forward().any(|&p| match self.ir.block(p).end {
            End::Switch { .. } => true,
            End::If { then, otherwise, .. } => then == otherwise,
            _ => false,
        })
    }

    /// How far out the label of a block is, if there is one.
    fn depth_of(&self, to: BlockId) -> Option<u32> {
        self.around.iter().rev().position(|&a| a == Around::Loop(to) || a == Around::Before(to)).map(|d| d as u32)
    }

    fn run(&mut self) {
        self.steps.push(Step::Tree(Ir::ENTRY));
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Tree(b) => {
                    if self.is_loop_header(b) {
                        self.f.loop_();
                        self.around.push(Around::Loop(b));
                        self.steps.push(Step::End);
                    }
                    let behind = self.dominators.children[b.idx()].iter().copied().filter(|&c| self.is_behind(c)).collect();
                    self.steps.push(Step::Within(b, behind));
                }
                Step::Within(b, mut behind) => match behind.pop() {
                    // The last one is the farthest.
                    Some(last) => {
                        self.f.block();
                        self.around.push(Around::Before(last));
                        self.steps.extend([Step::Tree(last), Step::End, Step::Within(b, behind)]);
                    }
                    None => self.block(b),
                },
                Step::Branch(to) => match self.depth_of(to) {
                    Some(depth) => self.f.br(depth),
                    None => self.steps.push(Step::Tree(to)),
                },
                Step::Else => self.f.op(Op::Else),
                Step::End => { self.f.op(Op::End); self.around.pop(); }
            }
        }
    }

    fn block(&mut self, b: BlockId) {
        let ir = self.ir;
        self.valid = self.live.valid[b.idx()].clone();
        let block = ir.block(b);
        for &phi in &block.phis {
            if self.live.used[phi.idx()] { self.has_value(phi); }
        }
        for &v in &block.instrs {
            if self.live.used[v.idx()] { self.value(v); }
        }
        self.end(b);
    }

    fn end(&mut self, b: BlockId) {
        let ir = self.ir;
        let block = ir.block(b);
        let info = Info { scope: block.end_scope, bci: block.end_bci, handlers: &block.end_handlers, state: block.end_state, after: Resume::Reexecute, live: vec![], deoptimizes: false };
        if block.polls {
            // Without fast allocations each poll collects too.
            if self.env.fast_allocation {
                self.f.address(self.env.poll_word());
                self.f.access(Access::I32Load, 0);
            } else {
                self.f.i32(1);
            }
            self.f.if_();
            self.call_vm(VmCall::Safepoint, [Argument::Number(0); 2], &Info { live: self.live.after[&Call::Poll(b)].clone(), handlers: info.handlers, ..info });
            self.f.op(Op::End);
        }
        for v in block.end.clone().operands_mut() { self.ensure(*v); }
        match block.end {
            End::Goto(to) => {
                self.move_to_phis(b, to);
                self.steps.push(Step::Branch(to));
            }
            End::If { cond, x, y, unordered, then, otherwise, .. } => {
                if then == otherwise { return self.steps.push(Step::Branch(then)); }
                self.compare(cond, x, y, unordered);
                match (self.depth_of(then), self.depth_of(otherwise)) {
                    (Some(depth), _) => { self.f.br_if(depth); self.steps.push(Step::Branch(otherwise)); }
                    (_, Some(depth)) => { self.f.op(Op::I32Eqz); self.f.br_if(depth); self.steps.push(Step::Branch(then)); }
                    _ => {
                        self.f.if_();
                        self.around.push(Around::If);
                        self.steps.extend([Step::End, Step::Branch(otherwise), Step::Else, Step::Branch(then)]);
                    }
                }
            }
            End::Switch { tag, ref cases, default, .. } => self.switch(tag, cases, default),
            End::Throw(v) => self.leave(VmCall::Throw, [Argument::Value(v), Argument::Number(0)], &info),
            End::Deoptimize => self.leave(VmCall::UncommonTrap, [Argument::Number(TrapReason::Unresolved as usize), Argument::Number(0)], &info),
            End::Return(value) => {
                if let Some(v) = value { self.get(v); }
                self.f.op(Op::Return);
            }
        }
    }

    fn switch(&mut self, tag: Value, cases: &[(i32, BlockId)], default: BlockId) {
        let depth = |g: &Self, to| g.depth_of(to).expect("each target of a switch has a label");
        let to_default = depth(self, default);
        if let (Some(&(low, _)), Some(&(high, _))) = (cases.first(), cases.last()) {
            let count = high as i64 - low as i64 + 1;
            if count <= 4 * cases.len() as i64 + 8 {
                let mut depths = vec![to_default; count as usize];
                for &(key, to) in cases { depths[(key as i64 - low as i64) as usize] = depth(self, to); }
                self.get(tag);
                self.f.i32(low);
                self.f.op(Op::I32Sub);
                return self.f.br_table(&depths, to_default);
            }
        }
        for (low, high, to) in switch_ranges(cases, default) {
            self.get(tag);
            self.f.i32(low);
            if low == high { self.f.op(Op::I32Eq); } else {
                self.f.op(Op::I32Sub);
                self.f.i32(high.wrapping_sub(low));
                self.f.op(Op::I32LeU);
            }
            let to = depth(self, to);
            self.f.br_if(to);
        }
        self.f.br(to_default);
    }

    /// LIRGenerator::move_to_phi
    fn move_to_phis(&mut self, from: BlockId, to: BlockId) {
        let phis = self.ir.block(to).phis.iter().copied().filter(|p| self.live.used[p.idx()]);
        let moves: Vec<_> = phis.map(|phi| (phi, self.ir.phi_operand(phi, from))).collect();
        for &(_, v) in &moves { self.ensure(v); }
        let moves: Vec<_> = moves.into_iter().filter(|&(phi, v)| self.local(v) != self.local(phi)).collect();
        for &(_, v) in &moves { self.get(v); }
        for &(phi, _) in moves.iter().rev() {
            let local = self.local(phi).expect("a phi has a local");
            self.f.set(local);
        }
    }

    // Values.

    fn ty(&self, v: Value) -> BasicType { self.ir.instr(v).ty }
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
    /// Its local has to be right.
    fn get(&mut self, v: Value) {
        match self.ir.instr(v).node {
            Node::Const(Const::Int(n)) => self.f.i32(n),
            Node::Const(Const::Long(n)) => self.f.i64(n),
            Node::Const(Const::Float(n)) => self.f.f32(n),
            Node::Const(Const::Double(n)) => self.f.f64(n),
            Node::Const(Const::Null) => self.f.i32(0),
            _ => { let local = self.local(v).expect("not a constant"); self.f.get(local); }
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
        self.f.set(local);
        self.has_value(v);
    }
    /// Its local has just got it.
    fn has_value(&mut self, v: Value) {
        self.valid.insert(v.idx());
        if self.live.is_stored.contains(v.idx()) { self.store_slot(v); }
    }

    fn slot(&self, v: Value) -> usize { self.live.slot[v.idx()].expect("a reference that is alive during a call") }
    fn store_slot(&mut self, v: Value) {
        self.f.get(self.frame);
        self.get(v);
        self.f.op(Op::I64ExtendI32U);
        self.f.access(Access::I64Store, slot_offset(self.slot(v)));
    }
    fn load_slot(&mut self, v: Value) {
        self.f.get(self.frame);
        self.f.access(Access::I32Load, slot_offset(self.slot(v)));
        let local = self.local(v).expect("a reference in a slot");
        self.f.set(local);
    }

    // Calls.

    /// LIR_Assembler::add_call_info
    fn add_call(&mut self, info: &Info) -> CallPlace {
        let ir = self.ir;
        let (mut values, mut references): (Vec<(Value, usize)>, Vec<Value>) = (vec![], info.live.clone());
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
        let pc_offset = FIRST_CALL + self.debug_info.len();
        self.slots = self.slots.max(self.first_value + values.len());
        self.debug_info.push(DebugInfo {
            pc_offset,
            positions: ir.positions(info.scope, info.bci).collect(),
            oops: references.iter().map(|&v| 8 * self.slot(v) as i32).chain(locks.iter().flatten().copied()).collect(),
            locks,
            // The interpreter runs them.
            handlers: info.handlers.iter().map(|e| ((e.depth, e.handler_bci), DEOPTIMIZATION)).collect(),
            states,
            objects: Box::default(),
        });
        CallPlace { return_address: self.begin + pc_offset, values, references }
    }

    fn set_return_address(&mut self, call: &CallPlace) {
        self.f.get(self.frame);
        self.f.address(call.return_address);
        self.f.access(Access::I32Store, RETURN_ADDRESS);
    }
    /// The address of the frame, as the VM knows it.
    fn push_frame(&mut self) {
        self.f.get(self.frame);
        self.f.i32(RETURN_ADDRESS_WORD as i32);
        self.f.op(Op::I32Add);
    }
    fn store_values(&mut self, call: &CallPlace) {
        for &(v, slot) in &call.values {
            self.f.get(self.frame);
            self.get(v);
            to_bits(&mut self.f, self.ir.instr(v).ty);
            self.f.access(Access::I64Store, slot_offset(slot));
        }
    }
    /// Those that aren't in their slots anyway.
    fn store_references(&mut self, call: &CallPlace) {
        for &v in &call.references { if !self.live.is_stored.contains(v.idx()) { self.store_slot(v); } }
    }

    /// Call a function of the VM: its arguments are on the stack.
    fn call_rust(&mut self, function: usize, params: &[ValType], result: Option<ValType>) {
        self.f.address(function);
        let ty = self.module.ty(params, result);
        self.f.call_indirect(ty);
    }

    fn argument(&mut self, argument: Argument) {
        match argument {
            Argument::Number(n) => self.f.i64(n as i64),
            Argument::Value(v) => { self.get(v); let ty = self.ty(v); to_bits(&mut self.f, ty); }
        }
    }

    /// Call the VM and never go on here.
    fn leave(&mut self, call: VmCall, arguments: [Argument; 2], info: &Info) {
        let (call, arguments) = if info.deoptimizes { (VmCall::PredicateFailed, [Argument::Number(0); 2]) } else { (call, arguments) };
        let place = self.add_call(info);
        self.store_references(&place);
        self.store_values(&place);
        self.set_return_address(&place);
        self.f.get(THREAD);
        self.push_frame();
        self.f.i32(call as i32);
        for a in arguments { self.argument(a); }
        self.call_rust(stubs::call_vm_and_leave as usize, &[ValType::I32, ValType::I32, ValType::I32, ValType::I64, ValType::I64], Some(ValType::I64));
        self.return_bits();
    }
    fn return_bits(&mut self) {
        from_bits(&mut self.f, self.result);
        self.f.op(Op::Return);
    }

    /// Behind a call: leave the frame if there is another return address. `result`: that of the
    /// call, in a local.
    fn check_return_address(&mut self, place: &CallPlace, result: Option<(BasicType, Local)>) {
        self.f.get(self.frame);
        self.f.access(Access::I32Load, RETURN_ADDRESS);
        self.f.address(place.return_address);
        self.f.op(Op::I32Ne);
        self.f.if_();
        // Without a state only an exception comes back so.
        if !self.debug_info.last().expect("just added").states.is_empty() {
            self.store_values(place);
            if let Some((ty, local)) = result {
                self.f.get(self.frame);
                self.f.i32(-(RESULT_OFFSET + RETURN_ADDRESS_WORD as i32));
                self.f.op(Op::I32Sub);
                self.f.get(local);
                to_bits(&mut self.f, ty);
                self.f.access(Access::I64Store, 0);
            }
        }
        self.f.get(THREAD);
        self.push_frame();
        self.call_rust(stubs::leave_frame as usize, &[ValType::I32; 2], Some(ValType::I64));
        self.return_bits();
        self.f.op(Op::End);
    }
    /// The collector may have moved them.
    fn load_references(&mut self, info: &Info) {
        for &v in &info.live { if self.valid.contains(v.idx()) { self.load_slot(v); } }
    }

    /// Call the VM in the rare case, inside an `if`. The bits of the result are in `long_temp`.
    fn call_vm(&mut self, call: VmCall, arguments: [Argument; 2], info: &Info) {
        self.call_vm_with(info, |g| {
            g.f.get(THREAD);
            g.push_frame();
            g.f.i32(call as i32);
            for a in arguments { g.argument(a); }
            g.call_rust(stubs::call_vm as usize, &[ValType::I32, ValType::I32, ValType::I32, ValType::I64, ValType::I64], Some(ValType::I64));
        });
    }
    fn call_vm_with(&mut self, info: &Info, call: impl FnOnce(&mut Self)) {
        let place = self.add_call(info);
        self.store_references(&place);
        self.set_return_address(&place);
        call(self);
        self.f.set(self.long_temp);
        self.check_return_address(&place, Some((BasicType::Long, self.long_temp)));
        self.load_references(info);
    }

    /// The method for a call is found in this local, if it isn't always the same one.
    fn find_method(&mut self, target: CallTarget, args: &[Value], info: &Info) -> Result<*const MethodInfo, Local> {
        let [method, temp, _] = self.temps;
        let receiver = |g: &mut Self| g.get(args[0]);
        let member = |g: &mut Self| g.get(*args.last().expect("a MemberName"));
        let load = |g: &mut Self, offset: usize| g.f.access(Access::I32Load, offset as u32);
        match target {
            CallTarget::Method(m) => return Ok(m),
            CallTarget::Selected(Selector::Virtual { index, .. }) => {
                receiver(self);
                load(self, KLASS as usize);
                load(self, VTABLE_OFFSET as usize);
                load(self, index * size_of::<usize>());
            }
            CallTarget::Selected(Selector::Interface { interface, index }) => {
                self.f.address(interface as usize);
                self.f.set(temp);
                self.find_interface(args[0], temp, info);
                load(self, index * size_of::<usize>());
            }
            // MethodHandles::generate_method_handle_dispatch
            CallTarget::InvokeBasic { form, vmentry, vmtarget } => {
                receiver(self);
                self.load(ElemType::Ref, form.offset() as u32, false);
                self.load(ElemType::Ref, vmentry.offset() as u32, false);
                load(self, vmtarget.offset());
            }
            CallTarget::Adapter => {
                member(self);
                self.f.op(Op::I32WrapI64);
                load(self, CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, code) + offset_of!(CachedMethodCode, method_ptr));
            }
            CallTarget::LinkTo { linker, vmtarget, vmindex } => match linker {
                Linker::Static | Linker::Special => { member(self); load(self, vmtarget.offset()); }
                Linker::Virtual => {
                    receiver(self);
                    load(self, KLASS as usize);
                    load(self, VTABLE_OFFSET as usize);
                    self.add_index(*args.last().expect("a MemberName"), vmindex);
                    load(self, 0);
                }
                Linker::Interface => {
                    member(self);
                    load(self, vmtarget.offset());
                    load(self, MethodInfo::HOLDER_OFFSET);
                    self.f.set(temp);
                    self.find_interface(args[0], temp, info);
                    self.add_index(*args.last().expect("a MemberName"), vmindex);
                    load(self, 0);
                }
            },
        }
        self.f.set(method);
        Err(method)
    }
    /// To the address of a table on the stack.
    fn add_index(&mut self, member: Value, vmindex: FieldRef) {
        self.get(member);
        self.f.access(Access::I32Load, vmindex.offset() as u32);
        self.f.i32(size_of::<usize>().ilog2() as i32);
        self.f.ops(&[Op::I32Shl, Op::I32Add]);
    }
    /// VtableStubs::create_itable_stub: the methods of the receiver's class for the interface in a
    /// local, on the stack.
    fn find_interface(&mut self, receiver: Value, interface: Local, info: &Info) {
        let entry = self.temps[0];
        self.get(receiver);
        self.f.access(Access::I32Load, KLASS);
        self.f.access(Access::I32Load, ITABLE_OFFSET as u32);
        self.f.set(entry);
        self.f.block();
        self.f.loop_();
        self.f.get(entry);
        self.f.access(Access::I32Load, offset_of!(InterfaceMethods, interface) as u32);
        self.f.get(interface);
        self.f.op(Op::I32Eq);
        self.f.br_if(1);
        self.f.get(entry);
        self.f.access(Access::I32Load, offset_of!(InterfaceMethods, interface) as u32);
        self.f.op(Op::I32Eqz);
        self.f.if_();
        // Nobody uses the references any more but for a state.
        let place = self.add_call(info);
        self.store_references(&place);
        self.store_values(&place);
        self.set_return_address(&place);
        self.f.get(THREAD);
        self.push_frame();
        self.get(receiver);
        self.f.get(interface);
        self.call_rust(stubs::throw_incompatible_class_change as usize, &[ValType::I32; 4], Some(ValType::I64));
        self.return_bits();
        self.f.op(Op::End);
        self.f.get(entry);
        self.f.i32(size_of::<InterfaceMethods>() as i32);
        self.f.op(Op::I32Add);
        self.f.set(entry);
        self.f.br(0);
        self.f.ops(&[Op::End, Op::End]);
        self.f.get(entry);
        self.f.access(Access::I32Load, offset_of!(InterfaceMethods, methods) as u32);
    }

    /// Call a method. `result`: the local for it.
    fn call_method(&mut self, target: CallTarget, args: &[Value], ty: BasicType, result: Option<Local>, info: &Info) {
        self.calls_methods = true;
        let method = self.find_method(target, args, info);
        // What finds the method isn't passed on.
        let args = if matches!(target, CallTarget::Adapter | CallTarget::LinkTo { .. }) { &args[..args.len() - 1] } else { args };
        let signature = Signature { params: args.iter().map(|&a| self.ty(a)).collect(), result: ty };
        let function = self.temps[1];
        let place = self.add_call(info);
        self.store_references(&place);
        self.set_return_address(&place);
        self.f.get(self.entries);
        match method {
            // SAFETY: a method stays as long as the VM.
            Ok(method) => match unsafe { &*method }.compilation.number() {
                Ok(number) => self.f.access(Access::I32Load, number * 4),
                Err(reason) => { self.failure = Some(reason); }
            },
            Err(local) => {
                self.f.get(local);
                self.f.access(Access::I32Load, FROM_COMPILED_ENTRY_OFFSET as u32);
                self.f.i32(2);
                self.f.ops(&[Op::I32Shl, Op::I32Add]);
                self.f.access(Access::I32Load, 0);
            }
        }
        self.f.tee(function);
        match val_type(ty) { Some(ty) => self.f.if_with(ty), None => self.f.if_() }
        let push = |g: &mut Self| {
            g.f.get(THREAD);
            g.f.get(g.frame);
            for &a in args { g.get(a); }
        };
        push(self);
        self.f.get(function);
        let of_method = function_type(&mut self.module, &signature);
        self.f.call_indirect(of_method);
        self.f.op(Op::Else);
        push(self);
        match method { Ok(method) => self.f.address(method as usize), Err(local) => self.f.get(local) }
        let caller = self.caller(&signature);
        self.f.call(caller);
        self.f.op(Op::End);
        if let Some(local) = result { self.f.set(local); }
        self.check_return_address(&place, result.map(|local| (ty, local)));
    }

    // Instructions.

    /// The condition of two values on the stack. If they are floating-point ones and unordered, it is
    /// `unordered`.
    fn compare(&mut self, cond: Cond, x: Value, y: Value, unordered: bool) {
        let ty = self.ty(x);
        if !is_float(ty) {
            if self.constant(y) == Some(0) && matches!(cond, Cond::Eq | Cond::Ne) {
                self.get(x);
                self.f.op(if ty == BasicType::Long { Op::I64Eqz } else { Op::I32Eqz });
                if cond == Cond::Ne { self.f.op(Op::I32Eqz); }
                return;
            }
            self.get(x);
            self.get(y);
            return self.f.op(comparison(cond, ty == BasicType::Long, false));
        }
        let mut test = |cond: Cond| {
            self.get(x);
            self.get(y);
            self.f.op(match (cond, ty) {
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
            self.f.op(Op::I32Or);
            if cond == Cond::Eq { self.f.op(Op::I32Eqz); }
        } else {
            test(cond.negate());
            self.f.op(Op::I32Eqz);
        }
    }

    /// Leave if the condition on the stack holds.
    fn leave_if(&mut self, call: VmCall, arguments: [Argument; 2], info: &Info) {
        self.f.if_();
        self.leave(call, arguments, info);
        self.f.op(Op::End);
    }
    fn null_check(&mut self, v: Value, info: &Info) {
        self.get(v);
        self.f.op(Op::I32Eqz);
        self.leave_if(VmCall::ThrowNullPointer, [Argument::Number(0); 2], info);
    }

    fn value(&mut self, v: Value) {
        let ir = self.ir;
        let Instr { ty, ref node, scope, bci, ref handlers, state, needs_null_check, needs_range_check, deoptimizes, .. } = *ir.instr(v);
        if matches!(node, Node::Const(_) | Node::Phi { .. }) { return; }
        for operand in node.clone().operands_mut() { self.ensure(*operand); }
        let after = if matches!(node, Node::RegisterFinalizer(_)) { Resume::Return } else { Resume::After { result: ty, in_vm_result: false } };
        let live = self.live.after.get(&Call::Instr(v)).cloned().unwrap_or_default();
        let info = Info { scope, bci, handlers, state, after, live, deoptimizes };
        // Of a check in front of a call.
        let for_check = Info { live: vec![], ..info };
        let none = [Argument::Number(0); 2];
        let [temp, temp1, _] = self.temps;
        match *node {
            Node::Const(_) | Node::Phi { .. } => {}
            Node::Param(_) => self.has_value(v),
            Node::Arith { op, x, y } => { self.arith(ty, op, x, y, &info); self.set(v); }
            Node::Negate(x) => {
                match ty {
                    BasicType::Float => { self.get(x); self.f.op(Op::F32Neg); }
                    BasicType::Double => { self.get(x); self.f.op(Op::F64Neg); }
                    BasicType::Long => { self.f.i64(0); self.get(x); self.f.op(Op::I64Sub); }
                    _ => { self.f.i32(0); self.get(x); self.f.op(Op::I32Sub); }
                }
                self.set(v);
            }
            Node::Shift { op, x, count } => {
                self.get(x);
                self.get(count);
                if ty == BasicType::Long {
                    self.f.op(Op::I64ExtendI32U);
                    self.f.op(match op { ShiftOp::Shl => Op::I64Shl, ShiftOp::Shr => Op::I64ShrS, ShiftOp::Ushr => Op::I64ShrU });
                } else {
                    self.f.op(match op { ShiftOp::Shl => Op::I32Shl, ShiftOp::Shr => Op::I32ShrS, ShiftOp::Ushr => Op::I32ShrU });
                }
                self.set(v);
            }
            Node::Convert { op, x } => { self.get(x); self.convert(op); self.set(v); }
            Node::Sqrt(x) => { self.get(x); self.f.op(Op::F64Sqrt); self.set(v); }
            Node::CallLeaf { function, ref args } => {
                for &a in args { self.get(a); }
                let params: Vec<_> = args.iter().filter_map(|&a| val_type(self.ty(a))).collect();
                self.call_rust(function, &params, val_type(ty));
                self.set(v);
            }
            Node::Compare { op, x, y } => {
                // For a long: (x > y) + (x >= y) - 1. If one is NaN, both are 0.
                let (first, second) = if op == CompareOp::NanIsGreater { (Cond::Lt, Cond::Le) } else { (Cond::Gt, Cond::Ge) };
                if op == CompareOp::NanIsGreater { self.f.i32(1); }
                self.compare(first, x, y, false);
                self.compare(second, x, y, false);
                self.f.op(Op::I32Add);
                if op != CompareOp::NanIsGreater { self.f.i32(1); }
                self.f.op(Op::I32Sub);
                self.set(v);
            }
            Node::IfOp { cond, x, y, then, otherwise } => {
                self.get(then);
                self.get(otherwise);
                self.compare(cond, x, y, false);
                self.f.op(Op::Select);
                self.set(v);
            }
            Node::RangeCheckPredicate { cond, unsigned, x, y } => {
                self.get(x);
                self.get(y);
                self.f.op(comparison(cond, false, unsigned));
                self.leave_if(VmCall::PredicateFailed, none, &info);
            }
            Node::LoadConstant { address } => self.load_static(v, address, false),
            Node::LoadStatic { address, volatile } => self.load_static(v, address, volatile),
            Node::StoreStatic { address, value, volatile, modified_oops } => {
                self.f.address(address);
                self.get(value);
                match (self.ty(value), volatile) {
                    (BasicType::Int, false) => self.f.access(Access::I32Store, 0),
                    (BasicType::Int, true) => self.f.atomic(Atomic::I32Store, 0),
                    (ty, _) => {
                        to_bits(&mut self.f, ty);
                        if volatile { self.f.atomic(Atomic::I64Store, 0) } else { self.f.access(Access::I64Store, 0) }
                    }
                }
                if let Some(flag) = modified_oops {
                    self.f.address(flag as usize);
                    self.f.i32(1);
                    self.f.access(Access::I32Store8, 0);
                }
            }
            Node::LoadField { obj, field, volatile } => {
                if needs_null_check { self.null_check(obj, &info); }
                self.get(obj);
                self.load(field.ty(), field.offset() as u32, volatile);
                self.set(v);
            }
            Node::StoreField { obj, field, value, volatile } => {
                if needs_null_check { self.null_check(obj, &info); }
                self.get(obj);
                self.get(value);
                self.store(field.ty(), field.offset() as u32, volatile);
                if field.ty() == ElemType::Ref {
                    self.get(obj);
                    self.mark_card(field.offset() as u32);
                }
            }
            Node::ArrayLength(x) => {
                if needs_null_check { self.null_check(x, &info); }
                self.get(x);
                self.f.access(Access::I32Load, ARRAY_LENGTH);
                self.set(v);
            }
            Node::LoadIndexed { array, index, elem } => {
                let offset = self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                self.load(elem, offset, false);
                self.set(v);
            }
            Node::StoreIndexed { array, index, elem, value } => {
                if elem == ElemType::Ref && !self.is_constant(value) {
                    // The checks of the array come first.
                    self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                    self.f.op(Op::Drop);
                    self.store_check(array, value, &info);
                    let offset = self.element(array, index, elem, false, false, &info);
                    self.f.tee(temp);
                    self.get(value);
                    self.store(elem, offset, false);
                    self.f.get(temp);
                    self.mark_card(offset);
                    return;
                }
                let offset = self.element(array, index, elem, needs_null_check, needs_range_check, &info);
                self.get(value);
                if elem == ElemType::Byte && !self.constant(value).is_some_and(|n| n & 1 == n) {
                    // It can be an array of booleans.
                    self.f.i32(1);
                    self.f.op(Op::I32And);
                    self.get(value);
                    self.get(array);
                    self.f.access(Access::I32Load, KLASS);
                    self.f.access(Access::I32Load8U, offset_of!(ClassFile, array_elem) as u32);
                    self.f.i32(ElemType::Boolean as i32);
                    self.f.ops(&[Op::I32Eq, Op::Select]);
                }
                // Null needs no mark.
                self.store(elem, offset, false);
            }
            Node::NewInstance(klass) => self.new_instance(v, klass, &info),
            Node::NewArray { klass, length } => {
                if self.env.fast_allocation {
                    self.f.get(THREAD);
                    self.f.address(klass as usize);
                    self.get(length);
                    self.call_rust(stubs::allocate_array as usize, &[ValType::I32; 3], Some(ValType::I32));
                    self.f.tee(temp);
                    self.f.op(Op::I32Eqz);
                } else {
                    self.f.i32(1);
                }
                self.f.if_();
                self.call_vm(VmCall::NewArray, [Argument::Number(klass as usize), Argument::Value(length)], &info);
                self.f.get(self.long_temp);
                self.f.op(Op::I32WrapI64);
                self.f.set(temp);
                self.f.op(Op::End);
                self.f.get(temp);
                self.set(v);
            }
            Node::NewMultiArray { klass, ref lengths } => {
                let words = argument_words(lengths.len());
                self.call_vm_with(&info, |g| {
                    // Below the frame.
                    g.f.get(g.frame);
                    g.f.i32(8 * words as i32);
                    g.f.op(Op::I32Sub);
                    g.f.set(temp);
                    let arguments = [Argument::Number(klass as usize), Argument::Number(lengths.len())].into_iter().chain(lengths.iter().map(|&l| Argument::Value(l)));
                    for (i, a) in arguments.enumerate() {
                        g.f.get(temp);
                        g.argument(a);
                        g.f.access(Access::I64Store, 8 * i as u32);
                    }
                    g.f.get(THREAD);
                    g.push_frame();
                    g.f.i32(VmCall::NewMultiArray as i32);
                    g.f.get(temp);
                    g.call_rust(stubs::call_vm_with as usize, &[ValType::I32; 4], Some(ValType::I64));
                });
                self.f.get(self.long_temp);
                self.f.op(Op::I32WrapI64);
                self.set(v);
            }
            Node::CheckCast { obj, klass } => {
                self.check_cast(obj, klass, VmCall::CheckCast, &info);
                self.get(obj);
                self.set(v);
            }
            Node::CheckReceiver { obj, klass } => self.check_cast(obj, klass, VmCall::CheckReceiver, &info),
            Node::InstanceOf { obj, klass } => {
                self.f.address(klass as usize);
                self.f.set(temp1);
                self.is_instance(v, temp1, obj, Some(klass), Argument::Number(klass as usize), &info);
            }
            Node::IsInstance { klass, obj } => {
                self.get(klass);
                self.f.op(Op::I32WrapI64);
                self.f.set(temp1);
                self.is_instance(v, temp1, obj, None, Argument::Value(klass), &info);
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
                self.f.get(THREAD);
                self.argument(Argument::Value(x));
                self.call_rust(function, &[ValType::I32, ValType::I64], Some(ValType::I32));
                self.f.op(Op::I32Eqz);
                self.f.if_();
                self.call_vm(call, [Argument::Value(x), Argument::Number(0)], &info);
                self.f.op(Op::End);
            }
            Node::GetClass(x) => {
                if needs_null_check { self.null_check(x, &for_check); }
                self.get(x);
                self.f.access(Access::I32Load, KLASS);
                self.f.access(Access::I32Load, offset_of!(ClassFile, java_mirror) as u32);
                self.f.tee(temp);
                self.f.op(Op::I32Eqz);
                self.f.if_();
                self.call_vm(VmCall::Mirror, [Argument::Value(x), Argument::Number(0)], &info);
                self.f.get(self.long_temp);
                self.f.op(Op::I32WrapI64);
                self.f.set(temp);
                self.f.op(Op::End);
                self.f.get(temp);
                self.set(v);
            }
            Node::LinkCallSite { class, index } => {
                // SAFETY: classes stay as long as the VM.
                let link = unsafe { &*class }.resolved_indy.cell(index).as_ptr();
                self.f.block();
                self.f.address(link as usize);
                self.f.access(Access::I32Load, 0);
                self.f.tee(temp);
                self.f.if_();
                self.f.get(temp);
                self.f.access(Access::I32Load8U, 0);
                self.f.op(Op::I32Eqz);
                self.f.br_if(1);
                self.f.op(Op::End);
                self.call_vm(VmCall::LinkCallSite, [Argument::Number(class as usize), Argument::Number(index)], &info);
                self.f.get(self.long_temp);
                self.f.op(Op::I32WrapI64);
                self.f.set(temp);
                self.f.op(Op::End);
                self.f.get(temp);
                self.f.op(Op::I64ExtendI32U);
                self.set(v);
            }
            Node::Appendix(x) => {
                self.get(x);
                self.f.op(Op::I32WrapI64);
                self.f.access(Access::I32Load, (CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, appendix)) as u32);
                self.set(v);
            }
            Node::RegisterFinalizer(x) => {
                self.get(x);
                self.f.access(Access::I32Load, KLASS);
                self.f.access(Access::I32Load8U, offset_of!(ClassFile, has_finalizer) as u32);
                self.f.if_();
                self.call_vm(VmCall::RegisterFinalizer, [Argument::Value(x), Argument::Number(0)], &info);
                self.f.op(Op::End);
            }
            Node::CurrentThread => {
                self.f.get(THREAD);
                self.f.access(Access::I32Load, THREAD_OBJECT);
                self.set(v);
            }
            Node::ArrayCopy { method, ref args } => {
                self.f.get(THREAD);
                for &a in args {
                    self.get(a);
                    if self.ty(a) == BasicType::Object { self.f.op(Op::I64ExtendI32U); }
                }
                self.call_rust(generic_arraycopy as usize, &[ValType::I32, ValType::I64, ValType::I32, ValType::I64, ValType::I32, ValType::I32], Some(ValType::I32));
                self.f.op(Op::I32Eqz);
                self.f.if_();
                self.call_method(CallTarget::Method(method), args, BasicType::Void, None, &info);
                self.load_references(&info);
                self.f.op(Op::End);
            }
            Node::UnsafeGet { obj, offset, elem, volatile } => {
                let offset = self.unsafe_address(obj, offset);
                self.load(elem, offset, volatile);
                self.set(v);
            }
            Node::UnsafePut { obj, offset, elem, value, volatile } => {
                let offset = self.unsafe_address(obj, offset);
                self.f.tee(temp);
                self.get(value);
                self.store(elem, offset, volatile);
                if elem == ElemType::Ref {
                    self.f.get(temp);
                    self.mark_card(offset);
                }
            }
            Node::CompareAndSet { obj, offset, elem, expected, new } => {
                let offset = self.unsafe_address(obj, offset);
                self.f.tee(temp);
                for x in [expected, new] {
                    self.get(x);
                    if elem == ElemType::Ref { self.compress(); }
                }
                self.f.atomic(if elem == ElemType::Long { Atomic::I64Cmpxchg } else { Atomic::I32Cmpxchg }, offset);
                self.get(expected);
                if elem == ElemType::Ref { self.compress(); }
                self.f.op(if elem == ElemType::Long { Op::I64Eq } else { Op::I32Eq });
                self.set(v);
                if elem == ElemType::Ref {
                    self.f.get(temp);
                    self.mark_card(offset);
                }
            }
            Node::GetAndUpdate { obj, offset, elem, update, value } => {
                let offset = self.unsafe_address(obj, offset);
                self.f.tee(temp);
                self.get(value);
                if elem == ElemType::Ref { self.compress(); }
                self.f.atomic(match (update, elem) {
                    (Update::Add, ElemType::Long) => Atomic::I64Add,
                    (Update::Add, _) => Atomic::I32Add,
                    (Update::Set, ElemType::Long) => Atomic::I64Xchg,
                    (Update::Set, _) => Atomic::I32Xchg,
                }, offset);
                if elem == ElemType::Ref { self.decompress(); }
                self.set(v);
                if elem == ElemType::Ref {
                    self.f.get(temp);
                    self.mark_card(offset);
                }
            }
            Node::NotStaticField { obj, offset, class } => {
                self.get(offset);
                self.f.i64(STATIC_FIELD_OFFSET_BASE);
                self.f.op(Op::I64GeS);
                self.f.if_();
                self.get(obj);
                self.f.if_();
                self.get(obj);
                self.f.access(Access::I32Load, KLASS);
                self.f.address(class as usize);
                self.f.op(Op::I32Eq);
                self.leave_if(VmCall::PredicateFailed, none, &info);
                self.f.ops(&[Op::End, Op::End]);
            }
            Node::Fence { .. } => self.f.fence(),
            Node::SetLockedObject(x) => {
                self.f.get(self.frame);
                self.get(x);
                self.f.op(Op::I64ExtendI32U);
                self.f.access(Access::I64Store, slot_offset(self.lock_slot(v)));
            }
            Node::LockedObject => {
                self.f.get(self.frame);
                self.f.access(Access::I32Load, slot_offset(self.lock_slot(v)));
                self.set(v);
            }
            Node::OsrLocal { buffer, index } => {
                self.get(buffer);
                self.f.op(Op::I32WrapI64);
                self.f.access(Access::I64Load, (index * size_of::<Slot>()) as u32);
                from_bits(&mut self.f, ty);
                self.set(v);
            }
            Node::NullCheck(x) => if needs_null_check { self.null_check(x, &info); },
            Node::NullAssert(x) => {
                self.get(x);
                self.leave_if(VmCall::UncommonTrap, [Argument::Number(TrapReason::NullAssert as usize), Argument::Number(0)], &info);
            }
            Node::ProfileCount { .. } | Node::ProfileType { .. } | Node::CountEvent { .. } => unreachable!("code with a profile"),
            Node::ExceptionObject => unreachable!("an exception handler"),
        }
    }

    /// That of the synchronized method which the instruction is in.
    fn lock_slot(&self, v: Value) -> usize { self.first_lock + self.ir.locks(self.ir.instr(v).scope).next().flatten().expect("a synchronized method") }

    fn arith(&mut self, ty: BasicType, op: ArithOp, x: Value, y: Value, info: &Info) {
        let is_long = ty == BasicType::Long;
        let divides = matches!(op, ArithOp::Div | ArithOp::Rem);
        if divides && !is_float(ty) {
            let divisor = self.constant(y).filter(|&n| n != 0);
            if divisor.is_none() {
                self.get(y);
                self.f.op(if is_long { Op::I64Eqz } else { Op::I32Eqz });
                self.leave_if(VmCall::ThrowDivisionByZero, [Argument::Number(0); 2], info);
            }
            // The least number divided by -1 doesn't fit.
            if op == ArithOp::Div && divisor.is_none_or(|n| n == -1) {
                let negate = |g: &mut Self| if is_long { g.f.i64(0); g.get(x); g.f.op(Op::I64Sub); } else { g.f.i32(0); g.get(x); g.f.op(Op::I32Sub); };
                if divisor.is_some() { return negate(self); }
                self.get(y);
                if is_long { self.f.i64(-1); self.f.op(Op::I64Eq); } else { self.f.i32(-1); self.f.op(Op::I32Eq); }
                self.f.if_with(if is_long { ValType::I64 } else { ValType::I32 });
                negate(self);
                self.f.op(Op::Else);
                self.get(x);
                self.get(y);
                self.f.op(if is_long { Op::I64DivS } else { Op::I32DivS });
                return self.f.op(Op::End);
            }
        }
        self.get(x);
        self.get(y);
        match ty {
            BasicType::Float | BasicType::Double => {
                let is_double = ty == BasicType::Double;
                self.f.op(match op {
                    ArithOp::Add => if is_double { Op::F64Add } else { Op::F32Add },
                    ArithOp::Sub => if is_double { Op::F64Sub } else { Op::F32Sub },
                    ArithOp::Mul => if is_double { Op::F64Mul } else { Op::F32Mul },
                    ArithOp::Div => if is_double { Op::F64Div } else { Op::F32Div },
                    ArithOp::Rem if is_double => return self.call_rust(stubs::drem as usize, &[ValType::F64; 2], Some(ValType::F64)),
                    ArithOp::Rem => return self.call_rust(stubs::frem as usize, &[ValType::F32; 2], Some(ValType::F32)),
                    op => unreachable!("{op:?} of {ty:?}"),
                });
            }
            _ => self.f.op(match (op, is_long) {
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
            F2i => return self.f.truncate(Truncate::I32F32),
            F2l => return self.f.truncate(Truncate::I64F32),
            D2i => return self.f.truncate(Truncate::I32F64),
            D2l => return self.f.truncate(Truncate::I64F64),
            F2d => Op::F64PromoteF32,
            D2f => Op::F32DemoteF64,
            I2b => Op::I32Extend8S,
            I2s => Op::I32Extend16S,
            I2c => { self.f.i32(0xffff); Op::I32And }
            FloatToBits => Op::I32ReinterpretF32,
            BitsToFloat => Op::F32ReinterpretI32,
            DoubleToBits => Op::I64ReinterpretF64,
            BitsToDouble => Op::F64ReinterpretI64,
        };
        self.f.op(op);
    }

    // Memory. The address is on the stack.

    fn compress(&mut self) { self.f.i32(compressed_oops::SHIFT as i32); self.f.op(Op::I32ShrU); }
    fn decompress(&mut self) { self.f.i32(compressed_oops::SHIFT as i32); self.f.op(Op::I32Shl); }

    fn load(&mut self, elem: ElemType, offset: u32, volatile: bool) {
        if volatile {
            let (access, then): (_, &[Op]) = match elem {
                ElemType::Boolean | ElemType::Byte => (Atomic::I32Load8U, &[Op::I32Extend8S]),
                ElemType::Char => (Atomic::I32Load16U, &[]),
                ElemType::Short => (Atomic::I32Load16U, &[Op::I32Extend16S]),
                ElemType::Int | ElemType::Ref => (Atomic::I32Load, &[]),
                ElemType::Long => (Atomic::I64Load, &[]),
                ElemType::Float => (Atomic::I32Load, &[Op::F32ReinterpretI32]),
                ElemType::Double => (Atomic::I64Load, &[Op::F64ReinterpretI64]),
            };
            self.f.atomic(access, offset);
            self.f.ops(then);
        } else {
            self.f.access(match elem {
                ElemType::Boolean | ElemType::Byte => Access::I32Load8S,
                ElemType::Char => Access::I32Load16U,
                ElemType::Short => Access::I32Load16S,
                ElemType::Int | ElemType::Ref => Access::I32Load,
                ElemType::Long => Access::I64Load,
                ElemType::Float => Access::F32Load,
                ElemType::Double => Access::F64Load,
            }, offset);
        }
        if elem == ElemType::Ref { self.decompress(); }
    }

    /// The value is above the address.
    fn store(&mut self, elem: ElemType, offset: u32, volatile: bool) {
        match elem {
            ElemType::Ref => self.compress(),
            ElemType::Boolean => { self.f.i32(1); self.f.op(Op::I32And); }
            _ => {}
        }
        if volatile {
            match elem { ElemType::Float => self.f.op(Op::I32ReinterpretF32), ElemType::Double => self.f.op(Op::I64ReinterpretF64), _ => {} }
            return self.f.atomic(match elem {
                ElemType::Boolean | ElemType::Byte => Atomic::I32Store8,
                ElemType::Char | ElemType::Short => Atomic::I32Store16,
                ElemType::Int | ElemType::Ref | ElemType::Float => Atomic::I32Store,
                ElemType::Long | ElemType::Double => Atomic::I64Store,
            }, offset);
        }
        self.f.access(match elem {
            ElemType::Boolean | ElemType::Byte => Access::I32Store8,
            ElemType::Char | ElemType::Short => Access::I32Store16,
            ElemType::Int | ElemType::Ref => Access::I32Store,
            ElemType::Long => Access::I64Store,
            ElemType::Float => Access::F32Store,
            ElemType::Double => Access::F64Store,
        }, offset);
    }

    fn load_static(&mut self, v: Value, address: usize, volatile: bool) {
        self.f.address(address);
        if volatile { self.f.atomic(Atomic::I64Load, 0) } else { self.f.access(Access::I64Load, 0) }
        from_bits(&mut self.f, self.ir.instr(v).ty);
        self.set(v);
    }

    /// CardTableBarrierSetAssembler::store_check: a reference was stored `offset` bytes from there.
    fn mark_card(&mut self, offset: u32) {
        if offset != 0 { self.f.i32(offset as i32); self.f.op(Op::I32Add); }
        self.f.i32(CARD_SHIFT as i32);
        self.f.op(Op::I32ShrU);
        self.f.address(byte_map_base());
        self.f.op(Op::I32Add);
        self.f.i32(DIRTY as i32);
        self.f.access(Access::I32Store8, 0);
    }

    /// Leaves an address on the stack, and gives the offset from there to the element.
    fn element(&mut self, array: Value, index: Value, elem: ElemType, needs_null_check: bool, needs_range_check: bool, info: &Info) -> u32 {
        if needs_null_check { self.null_check(array, info); }
        if needs_range_check {
            self.get(index);
            self.get(array);
            self.f.access(Access::I32Load, ARRAY_LENGTH);
            self.f.op(Op::I32GeU);
            self.leave_if(VmCall::ThrowRangeCheck, [Argument::Value(index), Argument::Value(array)], info);
        }
        self.get(array);
        let (scale, base) = (elem.log2_size() as u32, elem.base_offset() as u32);
        if let Some(offset) = self.constant(index).and_then(|i| i32::try_from((i << scale) + base as i64).ok()).filter(|&o| o >= 0) { return offset as u32; }
        self.get(index);
        if scale != 0 { self.f.i32(scale as i32); self.f.op(Op::I32Shl); }
        self.f.op(Op::I32Add);
        base
    }

    /// Of what Unsafe accesses: with null for the object it is any address.
    fn unsafe_address(&mut self, obj: Value, offset: Value) -> u32 {
        self.get(obj);
        if let Some(offset) = self.constant(offset).and_then(|o| u32::try_from(o).ok()) { return offset; }
        self.get(offset);
        self.f.ops(&[Op::I32WrapI64, Op::I32Add]);
        0
    }

    // Objects.

    fn new_instance(&mut self, v: Value, klass: *const ClassFile, info: &Info) {
        // SAFETY: classes stay.
        let slots = unsafe { &*klass }.size_if_known().expect("a class that can have instances");
        let size = JavaThread::bytes_of_slots(slots) as u32;
        let temp = self.temps[0];
        if self.env.fast_allocation {
            self.f.get(THREAD);
            self.f.access(Access::I32Load, TLAB_END);
            self.f.get(THREAD);
            self.f.access(Access::I32Load, TLAB_TOP);
            self.f.tee(temp);
            self.f.op(Op::I32Sub);
            self.f.i32(size as i32);
            self.f.op(Op::I32LtU);
        } else {
            self.f.i32(1);
        }
        self.f.if_();
        self.call_vm(VmCall::NewInstance, [Argument::Number(klass as usize), Argument::Number(0)], info);
        self.f.get(self.long_temp);
        self.f.op(Op::I32WrapI64);
        self.f.set(temp);
        self.f.op(Op::Else);
        self.f.get(THREAD);
        self.f.get(temp);
        self.f.i32(size as i32);
        self.f.op(Op::I32Add);
        self.f.access(Access::I32Store, TLAB_TOP);
        if size <= UNROLLED_CLEAR {
            for at in (INSTANCE_HEADER_BYTES..size).step_by(8) {
                self.f.get(temp);
                self.f.i64(0);
                self.f.access(Access::I64Store, at);
            }
        } else {
            self.f.get(temp);
            self.f.i32(INSTANCE_HEADER_BYTES as i32);
            self.f.op(Op::I32Add);
            self.f.i32(0);
            self.f.i32((size - INSTANCE_HEADER_BYTES) as i32);
            self.f.fill_memory();
        }
        // The class, and Oop::PROTOTYPE in the half after it.
        self.f.get(temp);
        self.f.i64(klass as usize as i64);
        self.f.access(Access::I64Store, KLASS);
        self.f.op(Op::End);
        self.f.get(temp);
        self.set(v);
    }

    /// Whether a class in a local is `klass` or below it, as far as its first fields tell, on the stack.
    fn is_known_subtype(&mut self, sub: Local, klass: *const ClassFile) {
        // SAFETY: classes stay.
        let sup = unsafe { &*klass };
        self.f.get(sub);
        self.f.address(klass as usize);
        self.f.op(Op::I32Eq);
        if sup.is_array_klass { return; }
        self.f.get(sub);
        self.f.access(Access::I32Load, match sup.super_depth_if_built() {
            Some(depth) if (depth as usize) < PRIMARY_SUPER_LIMIT => PRIMARY_SUPERS + (size_of::<usize>() * depth as usize) as u32,
            _ => SECONDARY_SUPER_CACHE,
        });
        self.f.address(klass as usize);
        self.f.ops(&[Op::I32Eq, Op::I32Or]);
    }

    /// MacroAssembler::check_klass_subtype_fast_path
    fn check_cast(&mut self, obj: Value, klass: *const ClassFile, call: VmCall, info: &Info) {
        let sub = self.temps[0];
        self.get(obj);
        self.f.if_();
        self.get(obj);
        self.f.access(Access::I32Load, KLASS);
        self.f.set(sub);
        self.is_known_subtype(sub, klass);
        self.f.op(Op::I32Eqz);
        self.f.if_();
        self.call_vm(call, [Argument::Number(klass as usize), Argument::Value(obj)], info);
        self.f.ops(&[Op::End, Op::End]);
    }

    /// The same for a class in a local, which the VM gets as `argument`. `klass`: if it is known. A
    /// class of 0 has no instances.
    fn is_instance(&mut self, v: Value, sup: Local, obj: Value, klass: Option<*const ClassFile>, argument: Argument, info: &Info) {
        let [sub, _, depth] = self.temps;
        let result = self.local(v).expect("a value");
        self.f.block();
        self.f.i32(0);
        self.f.set(result);
        self.get(obj);
        self.f.op(Op::I32Eqz);
        self.f.br_if(0);
        if klass.is_none() {
            self.f.get(sup);
            self.f.op(Op::I32Eqz);
            self.f.br_if(0);
        }
        self.get(obj);
        self.f.access(Access::I32Load, KLASS);
        self.f.set(sub);
        // It is one:
        match klass { Some(klass) => self.is_known_subtype(sub, klass), None => { self.f.get(sub); self.f.get(sup); self.f.op(Op::I32Eq); } }
        self.f.tee(result);
        self.f.br_if(0);
        // It isn't, if both have their place among the first supers.
        let built = |g: &mut Self| {
            g.f.get(sub);
            g.f.access(Access::I32Load8U, SUPER_DEPTH);
            g.f.i32(PRIMARY_SUPER_LIMIT as i32);
            g.f.op(Op::I32LeU);
        };
        match klass {
            // SAFETY: classes stay.
            Some(klass) => {
                let sup = unsafe { &*klass };
                if !sup.is_array_klass && sup.super_depth_if_built().is_some_and(|depth| (depth as usize) < PRIMARY_SUPER_LIMIT) {
                    built(self);
                    self.f.br_if(0);
                }
            }
            None => {
                self.f.get(sup);
                self.f.access(Access::I32Load8U, SUPER_DEPTH);
                self.f.tee(depth);
                self.f.i32(PRIMARY_SUPER_LIMIT as i32);
                self.f.op(Op::I32LtU);
                self.f.get(sup);
                self.f.access(Access::I32Load8U, offset_of!(ClassFile, is_array_klass) as u32);
                self.f.ops(&[Op::I32Eqz, Op::I32And]);
                built(self);
                self.f.op(Op::I32And);
                self.f.if_();
                self.primary_super(sub, depth);
                self.f.get(sup);
                self.f.op(Op::I32Eq);
                self.f.set(result);
                self.f.br(1);
                self.f.op(Op::End);
            }
        }
        self.call_vm(VmCall::InstanceOf, [argument, Argument::Value(obj)], info);
        self.f.get(self.long_temp);
        self.f.op(Op::I32WrapI64);
        self.f.set(result);
        self.f.op(Op::End);
        self.has_value(v);
    }
    fn primary_super(&mut self, sub: Local, depth: Local) {
        self.f.get(sub);
        self.f.get(depth);
        self.f.i32(size_of::<usize>().ilog2() as i32);
        self.f.ops(&[Op::I32Shl, Op::I32Add]);
        self.f.access(Access::I32Load, PRIMARY_SUPERS);
    }

    /// Whether a value can be an element of an array: if not, the VM throws.
    fn store_check(&mut self, array: Value, value: Value, info: &Info) {
        let [sub, sup, depth] = self.temps;
        self.f.block();
        self.get(value);
        self.f.op(Op::I32Eqz);
        self.f.br_if(0);
        self.get(value);
        self.f.access(Access::I32Load, KLASS);
        self.f.set(sub);
        self.get(array);
        self.f.access(Access::I32Load, KLASS);
        self.f.access(Access::I32Load, offset_of!(ClassFile, element_klass) as u32);
        self.f.tee(sup);
        self.f.if_();
        self.f.get(sub);
        self.f.get(sup);
        self.f.op(Op::I32Eq);
        self.f.br_if(1);
        self.f.get(sup);
        self.f.access(Access::I32Load8U, SUPER_DEPTH);
        self.f.tee(depth);
        self.f.i32(PRIMARY_SUPER_LIMIT as i32);
        self.f.op(Op::I32LtU);
        self.f.if_();
        self.primary_super(sub, depth);
        self.f.get(sup);
        self.f.op(Op::I32Eq);
        self.f.br_if(2);
        self.f.ops(&[Op::End, Op::End]);
        self.call_vm(VmCall::StoreCheck, [Argument::Value(array), Argument::Value(value)], info);
        self.f.op(Op::End);
    }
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
