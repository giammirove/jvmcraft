//! From bytecodes to the ideal graph (share/opto/parse1.cpp, parse2.cpp, graphKit.cpp).

use super::graph::{Activation, Alias, Cell, Extra, Graph, NodeId, Op, Out, Test};
use super::types::{Kind, Reference, Type};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::block_list::{BlockList, BytecodeBlock};
use crate::compiler::ci::bytecode_stream::{Bytecode, BytecodeStream};
use crate::compiler::ci::handler_table::HandlerTable;
use crate::compiler::ci::call_site::{INVOKEDYNAMIC, INVOKEVIRTUAL};
use crate::compiler::ci::constant_pool::ConstantPool;
use crate::compiler::ci::liveness::MethodLiveness;
use crate::compiler::ci::objects::ObjectConstant;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::ci::{has_balanced_monitors, Ci, Unavailable};
use crate::compiler::code::nmethod::Resume;
use crate::compiler::dependencies::Dependency;
use crate::compiler::method_data::{Profile, ProfileKind};
use crate::compiler::runtime::vm_calls::{TrapReason, VmCall};
use crate::compiler::Bailout;
use crate::runtime::oopmap::bytecodes::fast;
use crate::runtime::oopmap::cp_adapter::{monitors_at, oop_map_at};

const NONE: NodeId = NodeId::NONE;

/// PROB_FAIR, and the limits of a probability that comes from a profile (PROB_MIN, PROB_MAX).
pub(super) const FAIR: f32 = 0.5;
const MIN_PROBABILITY: f32 = 1e-6;
/// PROB_STATIC_FREQUENT
pub(super) const STATIC_FREQUENT: f32 = 0.9;
/// PROB_NEVER: what guards a trap.
pub(super) const NEVER: f32 = 1e-6;
/// COUNT_UNKNOWN
pub(super) const UNKNOWN_COUNT: f32 = -1.0;

/// GraphKit::map: where control is, the state of the memory, and the values of the interpreter's frame. A long or a
/// double has its second slot empty.
#[derive(Clone, Default)]
pub(super) struct Map {
    pub(super) control: NodeId,
    pub(super) memory: NodeId,
    pub(super) locals: Vec<NodeId>,
    pub(super) stack: Vec<NodeId>,
    /// What `monitorenter` has locked, the last one last (JVMState::monitor_obj).
    pub(super) monitors: Vec<NodeId>,
}

#[derive(Default)]
struct Block {
    /// The states that flow in, until the block is parsed.
    incoming: Vec<Map>,
    /// Of a loop header, once it is parsed: the loop, and the state with its phis.
    header: Option<Map>,
    is_parsed: bool,
}

impl Map {
    /// GraphKit::replace_in_map
    pub(super) fn replace(&mut self, old: NodeId, new: NodeId) {
        for v in self.locals.iter_mut().chain(&mut self.stack) { if *v == old { *v = new; } }
    }
}

/// Where a method that is inlined goes back to its caller. Without a value it is NONE.
pub(super) struct Exit { pub(super) control: NodeId, pub(super) memory: NodeId, pub(super) value: NodeId }

/// A method whose bytecodes are parsed (JVMState and Parse).
pub(super) struct Scope<'a> {
    pub(super) method: &'a MethodInfo,
    pub(super) pool: ConstantPool<'a>,
    pub(super) handlers: HandlerTable,
    /// What a synchronized method has locked.
    pub(super) lock: Option<NodeId>,
    pub(super) code: &'a [u8],
    list: BlockList,
    liveness: MethodLiveness,
    blocks: Vec<Block>,
    /// The operand stack before the bytecode being parsed (reexecute_sp).
    pub(super) stack_before: Vec<NodeId>,
    /// That is being parsed.
    block: Option<usize>,
    pub(super) bci: usize,
    pub(super) exits: Vec<Exit>,
    /// InlineTree::count_inline_bcs: its bytecodes and those inlined in it.
    pub(super) inlined_size: usize,
}

/// A method in which another one is inlined at `scope.bci`: without the arguments and the result
/// of the call.
pub(super) struct Caller<'a> {
    pub(super) scope: Scope<'a>,
    pub(super) map: Map,
}

pub(super) struct Parser<'a> {
    pub(super) g: Graph,
    pub(super) vm: &'a Ci,
    pub(super) scope: Scope<'a>,
    /// The outermost first.
    pub(super) callers: Vec<Caller<'a>>,
    pub(super) map: Map,
    pub(super) dependencies: Vec<Dependency>,
    pub(super) objects: Vec<ObjectConstant>,
    /// ciTypeFlow: only the types are asked for, along all ways. What the profile has seen of them
    /// so far doesn't matter then, and nothing is inlined.
    pub(super) is_type_flow: bool,
}

/// The graph of a method, which has not been optimized, and what it relies on.
pub(super) struct Parsed {
    pub(super) graph: Graph,
    pub(super) dependencies: Vec<Dependency>,
    pub(super) objects: Vec<ObjectConstant>,
}

impl<'a> Scope<'a> {
    pub(super) fn new(method: &'a MethodInfo, vm: &'a Ci, osr_bci: Option<usize>) -> Result<Self, Bailout> { Self::with_loops(method, vm, osr_bci, true) }
    /// `with_cloned_heads`: with the tests of loops at their ends.
    fn with_loops(method: &'a MethodInfo, vm: &'a Ci, osr_bci: Option<usize>, with_cloned_heads: bool) -> Result<Self, Bailout> {
        // Closing a memory session looks at their locals, and throws in them.
        if method.is_scoped() { return Err("@Scoped method"); }
        let attribute = method.get_code().ok_or("no code")?;
        let code = &attribute.get_code_vec()[..];
        let max_locals = attribute.get_max_locals() as usize;
        let handlers = HandlerTable::new(attribute);
        let mut list = match osr_bci { None => BlockList::build(code, &handlers, None, max_locals)?, Some(bci) => BlockList::build_from(bci, code, &handlers)? };
        if with_cloned_heads {
            let entry = osr_bci.map_or(0, |bci| list.by_bci[&bci]);
            let count = |b: &BytecodeBlock| method.compilation.data().and_then(|d| d.at(b.end)).map_or(0, |p| match p.kind {
                ProfileKind::Branch => p.taken(),
                ProfileKind::Jump => p.count(),
                _ => 0,
            });
            list.clone_loop_heads(entry, count)?;
        }
        let liveness = MethodLiveness::compute(code, &handlers, max_locals);
        let blocks = list.blocks.iter().map(|_| Block::default()).collect();
        // SAFETY: the holder outlives its method.
        let holder = unsafe { method.holder().as_ref() }.ok_or("method without a holder")?;
        Ok(Scope { method, pool: ConstantPool { vm, holder }, handlers, lock: None, code, list, liveness, blocks, stack_before: vec![], block: None, bci: 0, exits: vec![], inlined_size: code.len() })
    }
    /// Whether nothing but a throw comes between the start of the method and here.
    pub(super) fn is_in_first_block(&self) -> bool { self.list.blocks.get(1).is_none_or(|second| self.bci < second.bci) }
}

impl<'a> Parser<'a> {
    pub(super) fn parse(method: &'a MethodInfo, vm: &'a Ci, osr_bci: Option<usize>) -> Result<Parsed, Bailout> {
        let mut p = Self::new(method, vm, osr_bci)?;
        // InlineTree::check_can_parse
        if !has_balanced_monitors(p.scope.pool.holder, method) { return Err("unbalanced monitors"); }
        match osr_bci {
            None => p.enter_method()?,
            Some(bci) => p.enter_loop_of_interpreter(bci)?,
        }
        p.parse_blocks()?;
        let root = p.g.root;
        if p.g.node(root).ins.is_empty() { return Err("a method without an end"); }
        Ok(Parsed { graph: p.g, dependencies: p.dependencies, objects: p.objects })
    }

    fn new(method: &'a MethodInfo, vm: &'a Ci, osr_bci: Option<usize>) -> Result<Self, Bailout> {
        Ok(Parser { g: Graph::new(), vm, scope: Scope::new(method, vm, osr_bci)?, callers: vec![], map: Map::default(), dependencies: vec![], objects: vec![], is_type_flow: false })
    }

    fn enter_method(&mut self) -> Result<(), Bailout> {
        let start = self.start();
        let mut local = 0;
        let types = self.parameter_types();
        for (i, (&basic, ty)) in Signature::of(self.scope.method).params.iter().zip(types).enumerate() {
            self.map.locals[local] = self.g.make(Op::Param(i as u32), &[start], ty);
            local += basic.size();
        }
        if self.scope.method.is_synchronized() { self.lock_method()?; }
        self.jump_to(0)
    }

    fn start(&mut self) -> NodeId {
        let start = self.g.start;
        let memory = self.g.add(Op::Proj(Out::Memory), &[start], Type::Memory(Alias::ALL));
        let max_locals = self.scope.method.get_code().map_or(0, |c| c.get_max_locals() as usize);
        self.map = Map { control: start, memory, locals: vec![NONE; max_locals], ..Map::default() };
        start
    }

    /// Parse::load_interpreter_state: the locals of the interpreter's frame, in the OSR buffer.
    fn enter_loop_of_interpreter(&mut self, bci: usize) -> Result<(), Bailout> {
        let types = Self::types_at(self.scope.method, self.vm, bci)?;
        let start = self.start();
        self.scope.bci = bci;
        let buffer = self.g.make(Op::Param(0), &[start], Type::Raw(None));
        let live = oop_map_at(self.scope.pool.holder, self.scope.method, bci).ok_or("no oop map at the OSR entry")?.local_refs;
        for (i, ty) in types.iter().enumerate() {
            let Some(kind) = ty.kind() else { continue };
            // What the interpreter takes for dead its collector doesn't update.
            self.map.locals[i] = if kind == Kind::Ref && !live.contains(&i) { self.g.con(Type::NULL) } else { self.osr_local(buffer, i, kind) };
        }
        if self.scope.method.is_synchronized() { self.scope.lock = Some(self.osr_local(buffer, types.len(), Kind::Ref)); }
        // Parse::check_interpreter_type
        for (i, ty) in types.iter().enumerate() {
            let class = ty.as_reference().map_or(std::ptr::null(), |r| r.class);
            // SAFETY: classes stay.
            let Some(class) = (unsafe { class.as_ref() }) else { continue };
            let v = self.map.locals[i];
            if self.g.ty(v) != Type::NULL { self.map.locals[i] = self.check_interpreter_type(v, class); }
        }
        // What is locked is in locals, too. In one that isn't used again it can be missing: compiled
        // code that was deoptimized has cleared that.
        let used_again = |i: &usize| live.contains(i) && self.scope.liveness.at(bci).contains(*i);
        let mut locked = vec![];
        for locals in monitors_at(self.scope.pool.holder, self.scope.method, bci).ok_or("unknown monitors at the OSR entry")? {
            locked.push(locals.into_iter().find(used_again).ok_or("a monitor that no live local has at the OSR entry")?);
        }
        for local in locked {
            let object = match self.map.locals[local] { NONE => self.osr_local(buffer, local, Kind::Ref), object => object };
            self.map.monitors.push(object);
        }
        self.jump_to(bci)
    }
    fn osr_local(&mut self, buffer: NodeId, index: usize, kind: Kind) -> NodeId {
        let cell = match kind { Kind::Int => Cell::Int, Kind::Float => Cell::Float, Kind::Long => Cell::Long, Kind::Double => Cell::Double, _ => Cell::Wide };
        let offset = self.g.integer(Kind::Long, 8 * index as i64);
        self.g.make(Op::Load(cell, Alias::RAW), &[self.map.control, self.map.memory, buffer, offset], Type::any(kind))
    }

    /// The types of the locals at a loop of the method, by the way there from its start
    /// (ciTypeFlow::get_start_state with a non_osr_flow).
    fn types_at(method: &'a MethodInfo, vm: &'a Ci, bci: usize) -> Result<Vec<Type>, Bailout> {
        let mut p = Self::new(method, vm, None)?;
        // In the interpreter each jump back goes to the first block.
        p.scope = Scope::with_loops(method, vm, None, false)?;
        p.is_type_flow = true;
        p.enter_method()?;
        p.parse_blocks()?;
        let header = p.scope.list.by_bci.get(&bci).and_then(|&b| p.scope.blocks[b].header.as_ref()).ok_or("OSR entry that isn't reached")?;
        if !header.stack.is_empty() { return Err("stack not empty at OSR entry point"); }
        Ok(header.locals.iter().map(|&v| p.type_through_loops(v)).collect())
    }
    /// The type of all that can come to a value through phis.
    fn type_through_loops(&self, v: NodeId) -> Type {
        let (mut ty, mut todo, mut seen) = (Type::Top, vec![v], fxhash::FxHashSet::default());
        while let Some(v) = todo.pop() {
            if v == NONE || !seen.insert(v) { continue; }
            match self.g.op(v) {
                Op::Phi => todo.extend(&self.g.node(v).ins[1..]),
                // One that only tells that it isn't null.
                Op::Cast(Kind::Ref) if self.g.ty(v).as_reference().is_some_and(|r| r.class.is_null()) => todo.push(self.g.input(v, 1)),
                _ => ty = ty.meet(self.g.ty(v)),
            }
        }
        ty
    }

    fn parameter_types(&self) -> Vec<Type> {
        let mut types = vec![];
        if !self.scope.method.is_static() {
            // Not of an interface: its default methods run for any class.
            let class = if self.scope.pool.holder.is_interface() { std::ptr::null() } else { self.scope.pool.holder as *const _ };
            types.push(Type::Ref(Reference { class, ..Type::OBJECT.as_reference().expect("a reference") }));
        }
        let mut rest = &self.scope.method.get_descriptor()[1..];
        while !rest.starts_with(')') {
            let brackets = rest.bytes().take_while(|&b| b == b'[').count();
            let end = if rest[brackets..].starts_with('L') { rest.find(';').expect("the end of a class name") } else { brackets };
            let (descriptor, others) = rest.split_at(end + 1);
            types.push(match Kind::of(BasicType::of_field(descriptor)) { Some(Kind::Ref) | None => self.declared_type(descriptor), Some(kind) => Type::any(kind) });
            rest = others;
        }
        types
    }

    pub(super) fn is_reached(&self, control: NodeId) -> bool { self.g.ty(control) != Type::Top }
    /// GraphKit::stopped
    pub(super) fn is_stopped(&self) -> bool { !self.is_reached(self.map.control) }

    /// Parse::do_all_blocks
    pub(super) fn parse_blocks(&mut self) -> Result<(), Bailout> {
        for i in self.scope.list.reverse_post_order.clone() {
            let incoming = std::mem::take(&mut self.scope.blocks[i].incoming);
            self.scope.blocks[i].is_parsed = true;
            self.scope.block = Some(i);
            if incoming.is_empty() { continue; }
            let mut map = self.merge(incoming)?;
            if self.scope.list.blocks[i].is_loop_header {
                map = self.add_predicates(map, i);
                map = self.enter_loop(map);
                self.scope.blocks[i].header = Some(map.clone());
            }
            self.map = map;
            self.parse_block(i)?;
        }
        Ok(())
    }

    /// Parse::merge_common, once all paths are known that don't jump back.
    fn merge(&mut self, mut incoming: Vec<Map>) -> Result<Map, Bailout> {
        if incoming.len() == 1 { return Ok(incoming.remove(0)); }
        let controls: Vec<_> = std::iter::once(NONE).chain(incoming.iter().map(|m| m.control)).collect();
        let region = self.g.add(Op::Region, &controls, Type::Control);
        let (locals, stack) = (incoming[0].locals.len(), incoming[0].stack.len());
        let monitors = incoming[0].monitors.len();
        if incoming.iter().any(|m| m.stack.len() != stack) { return Err("operand stacks of different depths"); }
        if incoming.iter().any(|m| m.monitors.len() != monitors) { return Err("different numbers of monitors"); }
        let memory = if incoming.iter().all(|m| m.memory == incoming[0].memory) { incoming[0].memory } else {
            let ins: Vec<_> = std::iter::once(region).chain(incoming.iter().map(|m| m.memory)).collect();
            self.g.make(Op::Phi, &ins, Type::Memory(Alias::ALL))
        };
        let mut merged = Map { control: region, memory, locals: vec![NONE; locals], stack: vec![NONE; stack], monitors: vec![NONE; monitors] };
        for i in 0..locals {
            // Without a value on one path it isn't used behind the merge.
            merged.locals[i] = self.merge_values(region, incoming.iter().map(|m| m.locals[i])).unwrap_or(NONE);
        }
        for i in 0..stack {
            let values = incoming.iter().map(|m| m.stack[i]);
            if values.clone().all(|v| v == NONE) { continue; }
            merged.stack[i] = self.merge_values(region, values).ok_or("merge of different types")?;
        }
        for i in 0..monitors {
            merged.monitors[i] = self.merge_values(region, incoming.iter().map(|m| m.monitors[i])).ok_or("a monitor without an object")?;
        }
        Ok(merged)
    }
    pub(super) fn merge_values(&mut self, region: NodeId, values: impl Iterator<Item = NodeId> + Clone) -> Option<NodeId> {
        let first = values.clone().next()?;
        if values.clone().all(|v| v == first) { return Some(first); }
        let num = self.g.ty(first).kind()?;
        if values.clone().any(|v| self.g.ty(v).kind() != Some(num)) { return None; }
        let ins: Vec<_> = std::iter::once(region).chain(values).collect();
        // As precise as the values, which are all there.
        let of_all = ins[1..].iter().fold(Type::Top, |t, &v| t.meet(self.g.ty(v)));
        // PhiNode::unique_input: one value of which the paths know different things.
        let same = self.g.uncast(first);
        if ins[2..].iter().all(|&v| self.g.uncast(v) == same) {
            return Some(if self.g.ty(same).is_within(of_all) { same } else { self.g.make(Op::Cast(num), &[region, same], of_all) });
        }
        Some(self.g.make(Op::Phi, &ins, if num == Kind::Ref { of_all } else { Type::any(num) }))
    }

    /// GraphKit::add_parse_predicates: before a loop, branches to a trap that starts it in the
    /// interpreter. The one for its limit is next to it.
    fn add_predicates(&mut self, map: Map, block: usize) -> Map {
        self.scope.bci = self.scope.list.blocks[block].bci;
        self.scope.stack_before.clone_from(&map.stack);
        self.map = map;
        for reason in [TrapReason::Predicate, TrapReason::LoopLimit] {
            if self.is_stopped() || self.traps_too_often(reason) { continue; }
            let holds = self.g.add(Op::ParsePredicate, &[], Type::BOOL);
            let (fine, otherwise) = self.branch(holds, 1.0 - NEVER, UNKNOWN_COUNT);
            self.trap(otherwise, reason);
            self.map.control = fine;
        }
        self.map.clone()
    }

    /// ensure_phis_everywhere, for the locals that the loop changes. They get their other
    /// inputs from the jumps back.
    fn enter_loop(&mut self, map: Map) -> Map {
        let header = self.g.add(Op::Loop, &[NONE, map.control], Type::Control);
        let memory = self.g.add(Op::Phi, &[header, map.memory], Type::Memory(Alias::ALL));
        let mut inside = Map { control: header, memory, ..map };
        for i in 0..inside.locals.len() {
            if let Some(num) = self.g.ty(inside.locals[i]).kind().filter(|_| self.scope.list.requires_phi.contains(&i)) {
                inside.locals[i] = self.g.add(Op::Phi, &[header, inside.locals[i]], Type::any(num));
            }
        }
        // Monitors, too: after on-stack replacement a loop around it can come here with others.
        for v in inside.stack.iter_mut().chain(&mut inside.monitors) {
            if let Some(num) = self.g.ty(*v).kind() { *v = self.g.add(Op::Phi, &[header, *v], Type::any(num)); }
        }
        inside
    }

    /// Parse::merge: control goes on at `bci`, with the locals that are used there.
    pub(super) fn jump_to(&mut self, bci: usize) -> Result<(), Bailout> {
        let map = self.map.clone();
        self.jump_from(map, bci)
    }
    pub(super) fn jump_from(&mut self, map: Map, bci: usize) -> Result<(), Bailout> { self.jump_out(0, map, bci) }
    /// To a bytecode of the method that this one is inlined in, or of its caller, and so on.
    pub(super) fn jump_out(&mut self, depth: usize, mut map: Map, bci: usize) -> Result<(), Bailout> {
        if !self.is_reached(map.control) { return Ok(()); }
        let count = self.callers.len();
        let scope = if depth == 0 { &mut self.scope } else { &mut self.callers[count - depth].scope };
        let target = scope.list.successor(scope.block, bci).ok_or("jump into an instruction")?;
        let live = scope.liveness.at(bci);
        for (i, v) in map.locals.iter_mut().enumerate() { if !live.contains(i) { *v = NONE; } }
        if !scope.blocks[target].is_parsed { scope.blocks[target].incoming.push(map); return Ok(()); }

        let Some(header) = &scope.blocks[target].header else { return Err("jump back to a block that isn't a loop") };
        let pairs: Vec<_> = header.locals.iter().zip(&map.locals).chain(header.stack.iter().zip(&map.stack)).chain(header.monitors.iter().zip(&map.monitors))
            .map(|(&p, &v)| (p, v)).collect();
        let (control, memory) = (header.control, header.memory);
        if header.stack.len() != map.stack.len() { return Err("operand stacks of different depths"); }
        if header.monitors.len() != map.monitors.len() { return Err("different numbers of monitors"); }
        self.g.add_input(control, map.control);
        self.g.add_input(memory, map.memory);
        for (phi, v) in pairs {
            if self.g.op(phi) == Op::Phi && self.g.input(phi, 0) == control {
                // Another type, or no value, isn't used in the loop.
                let v = if self.g.ty(v).kind() == self.g.ty(phi).kind() { v } else { self.g.top };
                self.g.add_input(phi, v);
            } else if phi != NONE && self.g.uncast(v) != self.g.uncast(phi) && self.g.ty(phi).kind() != Some(Kind::Ref) {
                // One that the loop doesn't assign is still the same, if a check has told more
                // about it.
                return Err("a loop changes a value without a phi");
            }
        }
        Ok(())
    }

    /// Parse::do_one_block
    fn parse_block(&mut self, index: usize) -> Result<(), Bailout> {
        let start = self.scope.list.blocks[index].bci;
        for b in BytecodeStream::starting_at(self.scope.code, start) {
            if b.bci != start && self.scope.list.by_bci.contains_key(&b.bci) { return self.jump_to(b.bci); }
            self.scope.bci = b.bci;
            self.scope.stack_before.clone_from(&self.map.stack);
            match self.bytecode(&b) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(Unavailable::Unresolved) => { self.trap(self.map.control, TrapReason::Unresolved); return Ok(()); }
                Err(Unavailable::Unsupported(reason)) => return Err(reason),
            }
            if self.is_stopped() { return Ok(()); }
        }
        Err("bytecodes end without a return")
    }

    fn push(&mut self, v: NodeId) {
        self.map.stack.push(v);
        if self.g.ty(v).kind().is_some_and(|n| n.is_wide()) { self.map.stack.push(NONE); }
    }
    pub(super) fn pop(&mut self) -> Result<NodeId, Bailout> {
        match self.map.stack.pop() {
            Some(NONE) => self.map.stack.pop().ok_or("operand stack underflow"),
            Some(v) => Ok(v),
            None => Err("operand stack underflow"),
        }
    }
    /// The values of so many slots that no long or double is in.
    pub(super) fn pop_all(&mut self, count: usize) -> Result<Vec<NodeId>, Bailout> {
        let first = self.map.stack.len().checked_sub(count).ok_or("operand stack underflow")?;
        Ok(self.map.stack.split_off(first))
    }
    pub(super) fn pop_all_typed(&mut self, types: &[BasicType]) -> Result<Vec<NodeId>, Bailout> {
        let mut values = vec![NONE; types.len()];
        for (v, &ty) in values.iter_mut().zip(types).rev() {
            *v = self.pop()?;
            if self.g.ty(*v).kind() != Kind::of(ty) { return Err("argument of another type"); }
        }
        Ok(values)
    }
    fn push_math(&mut self, op: Op, num: Kind, operands: &[NodeId]) {
        let v = self.g.math(op, num, operands);
        // What is known to be dead still has a type.
        self.push_typed(v, num);
    }
    pub(super) fn push_typed(&mut self, v: NodeId, num: Kind) {
        self.map.stack.push(v);
        if num.is_wide() { self.map.stack.push(NONE); }
    }

    /// Parse::return_current
    fn leave_method(&mut self, value: NodeId) {
        let (control, memory) = (self.map.control, self.map.memory);
        if !self.is_reached(control) { return; }
        if !self.callers.is_empty() { return self.scope.exits.push(Exit { control, memory, value }); }
        let ins = [control, memory, value];
        self.end_path(Op::Return, &ins[..2 + value.is_some() as usize], Extra::None);
    }

    /// The end of a path: it leaves the compiled code.
    fn end_path(&mut self, op: Op, ins: &[NodeId], extra: Extra) -> NodeId {
        let n = self.g.add(op, ins, Type::Control);
        self.g.nodes[n.idx()].extra = extra;
        let root = self.g.root;
        self.g.add_input(root, n);
        n
    }

    /// GraphKit::add_safepoint_edges: the inputs with the values of the interpreter's frames, the
    /// outermost first.
    pub(super) fn add_state(&self, ins: &mut Vec<NodeId>, stack: &[NodeId], resume: Resume, has_handlers: bool) -> Vec<Activation> {
        let mut add = |scope: &Scope, locals: &[NodeId], stack: &[NodeId], monitors: &[NodeId], resume: Resume| {
            let first = ins.len();
            let live = scope.liveness.at(scope.bci);
            ins.extend(locals.iter().enumerate().map(|(i, &v)| if live.contains(i) { v } else { NONE }));
            let locals = first..ins.len();
            ins.extend(stack);
            let stack = locals.end..ins.len();
            ins.extend(monitors);
            let monitors = stack.end..ins.len();
            ins.extend(scope.lock);
            Activation { method: scope.method, bci: scope.bci, resume, lock: scope.lock.map(|_| monitors.end), locals, stack, monitors }
        };
        // Where only an exception comes back, and none of these methods handles it, no frame goes on.
        let is_left = resume == Resume::Throw && !has_handlers;
        let mut state: Vec<_> = self.callers.iter().map(|c| {
            if is_left { add(&c.scope, &[], &[], &[], Resume::Call) } else { add(&c.scope, &c.map.locals, &c.map.stack, &c.map.monitors, Resume::Call) }
        }).collect();
        // The method that throws has no stack.
        state.push(match resume {
            Resume::Throw if is_left => add(&self.scope, &[], &[], &[], resume),
            Resume::Throw => add(&self.scope, &self.map.locals, &[], &self.map.monitors, resume),
            _ => add(&self.scope, &self.map.locals, stack, &self.map.monitors, resume),
        });
        state
    }

    /// GraphKit::uncommon_trap: do the bytecode again in the interpreter.
    pub(super) fn trap(&mut self, control: NodeId, reason: TrapReason) {
        let mut ins = vec![control, self.map.memory];
        let state = self.add_state(&mut ins, &self.scope.stack_before, Resume::Reexecute, false);
        self.end_path(Op::Trap, &ins, Extra::Trap(reason, state));
    }

    /// GraphKit::create_and_map_if: the control where the condition is true, and where it is false.
    /// One that is known already goes one way only.
    pub(super) fn branch(&mut self, condition: NodeId, probability: f32, count: f32) -> (NodeId, NodeId) {
        if let Some(v) = self.g.constant(condition) { return if v != 0 { (self.map.control, self.g.top) } else { (self.g.top, self.map.control) }; }
        let n = self.g.add(Op::If, &[self.map.control, condition], Type::Paths([true, true]));
        self.g.nodes[n.idx()].extra = Extra::Branch { probability, count };
        (self.g.add(Op::IfProj(true), &[n], Type::Control), self.g.add(Op::IfProj(false), &[n], Type::Control))
    }

    pub(super) fn condition(&mut self, op: Op, test: Test, x: NodeId, y: NodeId) -> NodeId {
        let cmp = self.g.make(op, &[NONE, x, y], Type::CC);
        self.g.make(Op::Bool(test), &[NONE, cmp], Type::BOOL)
    }

    /// GraphKit::zero_check_int and its like: before a division.
    fn zero_check(&mut self, divisor: NodeId, num: Kind) -> Result<(), Bailout> {
        let zero = self.g.integer(num, 0);
        let is_not_zero = self.condition(Op::Cmp(num), Test::Ne, divisor, zero);
        let (fine, otherwise) = self.branch(is_not_zero, 1.0 - NEVER, UNKNOWN_COUNT);
        if self.is_reached(otherwise) { self.fail(otherwise, TrapReason::DivisionByZero, VmCall::ThrowDivisionByZero, &[])?; }
        self.map.control = fine;
        Ok(())
    }

    /// Of the bytecode that is parsed.
    pub(super) fn profile_here(&self) -> Option<Profile<'a>> { self.scope.method.compilation.data()?.at(self.scope.bci) }
    /// Parse::branch_prediction: how often the branch here is taken, and how often it is reached.
    fn branch_prediction(&self, test: Test, is_backward: bool) -> (f32, f32) {
        // dynamic_branch_prediction
        let counts = self.profile_here().filter(|p| p.kind == ProfileKind::Branch).map(|p| (p.taken(), p.not_taken()));
        // Too few can't tell.
        if let Some((taken, not_taken)) = counts.filter(|(taken, not_taken)| taken + not_taken >= 40) {
            let sum = (taken + not_taken) as f32;
            let probability = match (taken, not_taken) {
                (0, _) => MIN_PROBABILITY / 2.0,
                (_, 0) => 1.0 - MIN_PROBABILITY / 2.0,
                _ => (taken as f32 / sum).clamp(MIN_PROBABILITY, 1.0 - MIN_PROBABILITY),
            };
            return (probability, sum);
        }
        let probability = match test { _ if is_backward => STATIC_FREQUENT, Test::Eq => 1.0 - STATIC_FREQUENT, Test::Ne => STATIC_FREQUENT, _ => FAIR };
        (probability, UNKNOWN_COUNT)
    }
    /// Parse::adjust_map_after_if: control goes on at `bci`, where `test` holds for `x` and `y`, or
    /// a trap takes the place of a way that was never gone (path_is_suitable_for_uncommon_trap).
    fn go_if(&mut self, control: NodeId, probability: f32, bci: usize, test: Test, x: NodeId, y: NodeId) -> Result<(), Bailout> {
        if !self.is_reached(control) { return Ok(()); }
        if probability < MIN_PROBABILITY && !self.is_type_flow && !self.traps_too_often(TrapReason::UnstableIf) {
            self.trap(control, TrapReason::UnstableIf);
            return Ok(());
        }
        let before = self.map.clone();
        self.map.control = control;
        if self.g.ty(y).is_constant() { self.sharpen_after_if(test, x, y); } else if self.g.ty(x).is_constant() { self.sharpen_after_if(test, y, x); }
        self.jump_to(bci)?;
        self.map = before;
        Ok(())
    }
    /// Parse::sharpen_type_after_if: what a comparison with a constant tells of a value.
    fn sharpen_after_if(&mut self, test: Test, v: NodeId, constant: NodeId) {
        let (known, ty) = (self.g.ty(v), self.g.ty(constant));
        // It would be useless.
        if known.is_constant() || !self.map.locals.contains(&v) && !self.map.stack.contains(&v) { return; }
        match test {
            // Not the constant itself, so that it is still the same value where ways meet.
            Test::Eq if known.kind() == Some(Kind::Int) || ty == Type::NULL => {
                let cast = self.g.add(Op::Cast(known.kind().expect("a value")), &[self.map.control, v], ty);
                self.map.replace(v, cast);
            }
            Test::Eq => self.map.replace(v, constant),
            Test::Ne if ty == Type::NULL && known.can_be_null() => { self.cast_not_null(v); }
            _ => {}
        }
    }

    /// Parse::maybe_add_safepoint and add_safepoint: a poll before a jump back.
    fn poll(&mut self) {
        let mut ins = vec![self.map.control, self.map.memory];
        let state = self.add_state(&mut ins, &self.scope.stack_before, Resume::Reexecute, false);
        self.map.control = self.end_path(Op::SafePoint, &ins, Extra::State(state));
    }

    /// Whether the block ends.
    fn bytecode(&mut self, b: &Bytecode) -> Result<bool, Unavailable> {
        const NUMS: [Kind; 5] = [Kind::Int, Kind::Long, Kind::Float, Kind::Double, Kind::Ref];
        const CELLS: [Cell; 8] = [Cell::Int, Cell::Long, Cell::Float, Cell::Double, Cell::Narrow, Cell::Byte, Cell::Char, Cell::Short];
        let (op, operands, wide) = if b.op == 0xc4 { (b.operands[0], &b.operands[1..], true) } else { (b.op, b.operands, false) };
        let u16_at = |i: usize| (operands[i] as u16) << 8 | operands[i + 1] as u16;
        let index = || if wide { u16_at(0) as usize } else { operands[0] as usize };
        let i32_at = |i: usize| i32::from_be_bytes(operands[i..i + 4].try_into().expect("four bytes"));
        let next = b.bci + 1 + b.operands.len();
        let target = |offset: i32| (b.bci as i32 + offset) as usize;
        let num = |first: u8| NUMS[(op - first) as usize % 4];
        match op {
            0x00 => {}
            0x01 => self.constant(Type::NULL),
            0x02..=0x08 => self.constant(Type::int(op as i32 - 3)),
            0x09..=0x0a => self.constant(Type::integer(Kind::Long, op as i64 - 9)),
            0x0b..=0x0d => self.constant(Type::Float(Some(((op - 0x0b) as f32).to_bits()))),
            0x0e..=0x0f => self.constant(Type::Double(Some(((op - 0x0e) as f64).to_bits()))),
            0x10 => self.constant(Type::int(operands[0] as i8 as i32)),
            0x11 => self.constant(Type::int(u16_at(0) as i16 as i32)),
            0x12 => self.load_constant(operands[0] as usize)?,
            0x13 | 0x14 => self.load_constant(u16_at(0) as usize)?,
            0x15..=0x19 => self.load_local(index(), NUMS[(op - 0x15) as usize])?,
            0x1a..=0x2d => self.load_local((op - 0x1a) as usize % 4, NUMS[(op - 0x1a) as usize / 4])?,
            0x2e..=0x35 => self.array_load(CELLS[(op - 0x2e) as usize])?,
            0x4f..=0x56 => self.array_store(CELLS[(op - 0x4f) as usize])?,
            0x36..=0x3a => self.store_local(index(), NUMS[(op - 0x36) as usize])?,
            0x3b..=0x4e => self.store_local((op - 0x3b) as usize % 4, NUMS[(op - 0x3b) as usize / 4])?,
            0x57..=0x5f => self.stack_op(op)?,
            0x60..=0x73 => {
                let num = num(0x60);
                let node = [Op::Add(num), Op::Sub(num), Op::Mul(num), Op::Div(num), Op::Rem(num)][(op - 0x60) as usize / 4];
                let (y, x) = (self.pop()?, self.pop()?);
                let v = if num.is_integer() && op >= 0x6c {
                    self.zero_check(y, num)?;
                    if self.is_stopped() { return Ok(true); }
                    let control = if self.g.ty(y).as_range().is_some_and(|r| r.lo <= 0 && r.hi >= 0) { self.map.control } else { NONE };
                    self.g.make(node, &[control, x, y], Type::any(num))
                } else {
                    self.g.math(node, num, &[x, y])
                };
                self.push_typed(v, num);
            }
            0x74..=0x77 => {
                let (num, x) = (num(0x74), self.pop()?);
                if num.is_integer() {
                    let zero = self.g.integer(num, 0);
                    self.push_math(Op::Sub(num), num, &[zero, x]);
                } else {
                    self.push_math(Op::Neg(num), num, &[x]);
                }
            }
            0x78..=0x83 => {
                let num = NUMS[(op - 0x78) as usize % 2];
                let node = [Op::Shl(num), Op::Shr(num), Op::Ushr(num), Op::And(num), Op::Or(num), Op::Xor(num)][(op - 0x78) as usize / 2];
                let (y, x) = (self.pop()?, self.pop()?);
                self.push_math(node, num, &[x, y]);
            }
            0x84 => {
                let delta = if wide { u16_at(2) as i16 as i32 } else { operands[1] as i8 as i32 };
                let (x, delta) = (self.map.locals[index()], self.g.int(delta));
                self.map.locals[index()] = self.g.math(Op::Add(Kind::Int), Kind::Int, &[x, delta]);
            }
            0x85..=0x90 => {
                use Kind::*;
                let (from, to) = [(Int, Long), (Int, Float), (Int, Double), (Long, Int), (Long, Float), (Long, Double),
                    (Float, Int), (Float, Long), (Float, Double), (Double, Int), (Double, Long), (Double, Float)][(op - 0x85) as usize];
                let x = self.pop()?;
                self.push_math(Op::Convert(from, to), to, &[x]);
            }
            0x91 | 0x93 => {
                let (x, count) = (self.pop()?, self.g.int(if op == 0x91 { 24 } else { 16 }));
                let left = self.g.math(Op::Shl(Kind::Int), Kind::Int, &[x, count]);
                self.push_math(Op::Shr(Kind::Int), Kind::Int, &[left, count]);
            }
            0x92 => {
                let (x, mask) = (self.pop()?, self.g.int(0xffff));
                self.push_math(Op::And(Kind::Int), Kind::Int, &[x, mask]);
            }
            0x94..=0x98 => {
                let num = match op { 0x94 => Kind::Long, 0x95 | 0x96 => Kind::Float, _ => Kind::Double };
                let (y, x) = (self.pop()?, self.pop()?);
                let v = if matches!(op, 0x96 | 0x98) {
                    // Greater if one isn't a number: less, the other way round.
                    let (less, zero) = (self.g.make(Op::Cmp(num), &[NONE, y, x], Type::CC), self.g.int(0));
                    self.g.make(Op::Sub(Kind::Int), &[NONE, zero, less], Type::CC)
                } else {
                    self.g.make(Op::Cmp(num), &[NONE, x, y], Type::CC)
                };
                self.push(v);
            }
            0x99..=0xa6 | 0xc6 | 0xc7 => {
                let first = if op < 0xc6 { 0x99 } else { 0xc6 };
                let test = [Test::Eq, Test::Ne, Test::Lt, Test::Ge, Test::Gt, Test::Le][(op - first) as usize % 6];
                let kind = if op < 0xa5 { Kind::Int } else { Kind::Ref };
                let y = match op { 0x99..=0x9e => self.g.int(0), 0xc6 | 0xc7 => self.g.con(Type::NULL), _ => self.pop()? };
                let x = self.pop()?;
                let to = target(u16_at(0) as i16 as i32);
                if to <= b.bci { self.poll(); }
                let condition = match self.compare_objects(x, y) {
                    Some(is_same) => self.g.int((is_same == (test == Test::Eq)) as i32),
                    None => self.condition(Op::Cmp(kind), test, x, y),
                };
                let (probability, count) = self.branch_prediction(test, to <= b.bci);
                let (taken, not_taken) = self.branch(condition, probability, count);
                self.go_if(taken, probability, to, test, x, y)?;
                self.go_if(not_taken, 1.0 - probability, next, test.negate(), x, y)?;
                return Ok(true);
            }
            0xa7 | 0xc8 => {
                let to = target(if op == 0xa7 { u16_at(0) as i16 as i32 } else { i32_at(0) });
                if to <= b.bci { self.poll(); }
                self.jump_to(to)?;
                return Ok(true);
            }
            0xaa | 0xab => {
                // Operands are aligned to four bytes from the start of the method.
                let base = (b.bci + 4) / 4 * 4 - b.bci - 1;
                let word = |i: usize| i32_at(base + 4 * i);
                let default = target(word(0));
                let cases: Vec<(i32, usize)> = if op == 0xaa {
                    let (low, high) = (word(1), word(2));
                    (low..=high).map(|key| (key, target(word(3 + (key as i64 - low as i64) as usize)))).collect()
                } else {
                    (0..word(1) as usize).map(|i| (word(2 + 2 * i), target(word(3 + 2 * i)))).collect()
                };
                if default <= b.bci || cases.iter().any(|c| c.1 <= b.bci) { self.poll(); }
                match cases.first() {
                    None => { self.pop()?; self.jump_to(default)?; }
                    Some(&(low, _)) if op == 0xaa => self.table_switch(low, &cases.iter().map(|c| c.1).collect::<Vec<_>>(), default)?,
                    _ => self.lookup_switch(&cases, default)?,
                }
                return Ok(true);
            }
            0xac..=0xb0 => {
                let mut v = self.pop()?;
                // The result is as narrow as the method declares.
                let narrow = match self.scope.method.get_descriptor().rsplit(')').next() {
                    Some("Z") => Some((1, true)),
                    Some("C") => Some((0xffff, true)),
                    Some("B") => Some((24, false)),
                    Some("S") => Some((16, false)),
                    _ => None,
                };
                if let Some((c, is_mask)) = narrow {
                    let c = self.g.int(c);
                    v = if is_mask { self.g.math(Op::And(Kind::Int), Kind::Int, &[v, c]) } else {
                        let left = self.g.math(Op::Shl(Kind::Int), Kind::Int, &[v, c]);
                        self.g.math(Op::Shr(Kind::Int), Kind::Int, &[left, c])
                    };
                }
                self.unlock_method()?;
                self.leave_method(v);
                return Ok(true);
            }
            0xb1 => {
                if self.scope.code[self.scope.bci] == fast::RETURN_REGISTER_FINALIZER {
                    self.register_finalizer()?;
                    if self.is_stopped() { return Ok(true); }
                }
                self.unlock_method()?;
                self.leave_method(NONE);
                return Ok(true);
            }
            0xb2 => self.get_static(u16_at(0) as usize)?,
            0xb3 => self.put_static(u16_at(0) as usize)?,
            0xb4 => self.get_field(u16_at(0) as usize)?,
            0xb5 => self.put_field(u16_at(0) as usize)?,
            // By the number of the call site, not by its constant.
            INVOKEDYNAMIC => self.invoke(op, u16_at(2) as usize)?,
            INVOKEVIRTUAL..INVOKEDYNAMIC => self.invoke(op, u16_at(0) as usize)?,
            0xbb => self.new_instance(u16_at(0) as usize)?,
            0xbc => self.new_array(self.array_class_of(operands[0])?)?,
            0xbd => self.new_array(self.scope.pool.array_of(self.scope.pool.klass(u16_at(0) as usize)?)?)?,
            0xbe => {
                let array = self.pop()?;
                let array = self.null_check(array)?;
                if self.is_stopped() { return Ok(true); }
                let length = self.array_length(array);
                self.push_typed(length, Kind::Int);
            }
            0xbf => { self.throw()?; return Ok(true); }
            0xc0 => self.check_cast(u16_at(0) as usize)?,
            0xc1 => self.instance_of(u16_at(0) as usize)?,
            0xc2 | 0xc3 => self.monitor(op == 0xc2)?,
            0xc5 => self.new_multi_array(u16_at(0) as usize, operands[2] as usize)?,
            _ => return Err("bytecode that C2 doesn't compile".into()),
        }
        Ok(false)
    }

    pub(super) fn constant(&mut self, ty: Type) {
        let v = self.g.con(ty);
        self.push(v);
    }

    fn load_local(&mut self, index: usize, num: Kind) -> Result<(), Bailout> {
        let v = self.map.locals[index];
        if self.g.ty(v).kind() != Some(num) && v != self.g.top { return Err("local without a value"); }
        self.push_typed(v, num);
        Ok(())
    }
    fn store_local(&mut self, index: usize, num: Kind) -> Result<(), Bailout> {
        let v = self.pop()?;
        // It may overwrite the second half of the value before it.
        if index > 0 && self.g.ty(self.map.locals[index - 1]).kind().is_some_and(|n| n.is_wide()) { self.map.locals[index - 1] = NONE; }
        self.map.locals[index] = v;
        if num.is_wide() { self.map.locals[index + 1] = NONE; }
        Ok(())
    }

    /// pop to swap: they move slots, whatever is in them.
    fn stack_op(&mut self, op: u8) -> Result<(), Bailout> {
        let stack = &mut self.map.stack;
        let depth = stack.len();
        let (moved, below) = match op {
            0x57 | 0x58 => { stack.truncate(depth.checked_sub((op - 0x56) as usize).ok_or("operand stack underflow")?); return Ok(()); }
            0x5f => { if depth < 2 { return Err("operand stack underflow"); } stack.swap(depth - 1, depth - 2); return Ok(()); }
            0x59..=0x5b => (1, (op - 0x59) as usize),
            _ => (2, (op - 0x5c) as usize),
        };
        let at = depth.checked_sub(moved + below).ok_or("operand stack underflow")?;
        let top = stack[depth - moved..].to_vec();
        stack.splice(at..at, top);
        Ok(())
    }
}
