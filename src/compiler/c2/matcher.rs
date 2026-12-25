//! From the ideal graph to machine nodes (share/opto/matcher.cpp), with rules by hand
//! instead of those of x86_64.ad: an instruction takes in what only it needs.

#[cfg(target_arch = "x86_64")]
use super::arrays::{EQUAL_PLACES, HASH_PLACES};
use super::graph::{Activation, Alias, Cell, Extra, Graph, NodeId, Op, Out, Test, VectorOp};
#[cfg(target_arch = "x86_64")]
use super::graph::Callee;
use super::machine::*;
use super::memory::{BASE, CONTROL, MEMORY, OFFSET, VALUE};
use super::types::{Kind, Type};
use crate::compiler::asm::operations::{Alu, CountBits, ShiftKind, Sse};
#[cfg(target_arch = "x86_64")]
use crate::compiler::asm::x86_64::Reg;
#[cfg(target_arch = "x86_64")]
use crate::compiler::ci::call_site::CallTarget;
use crate::compiler::ci::intrinsics::BitOp;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::runtime::stubs::ArgLocation;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::stubs::java_calling_convention;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::call_linking::LINK_TO_MEMBER;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::fmod::{drem, frem};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::Bailout;
use crate::runtime::types::Oop;
use std::mem::{offset_of, size_of};
use fxhash::FxHashMap as HashMap;

/// Machine nodes in no order yet, but for those that make up the control flow.
pub(super) struct Matched {
    pub(super) nodes: Vec<MachineNode>,
    pub(super) blocks: Vec<Block>,
    /// By block: what stays there, in this order.
    pub(super) pinned: Vec<Vec<usize>>,
    /// How likely a branch goes to its first successor, by block, if it is known.
    pub(super) probabilities: Vec<Option<f64>>,
    /// The nodes that write to memory, by a state that they change.
    pub(super) writers: HashMap<NodeId, Vec<Writer>>,
}

/// Something that comes behind all loads of the state it changes.
#[derive(Copy, Clone)]
pub(super) struct Writer {
    pub(super) alias: Alias,
    /// A node; or for a phi the block that its value comes from, at whose end it changes.
    pub(super) node: Option<usize>,
    pub(super) block: usize,
}

/// Where a load is from.
#[derive(Copy, Clone)]
pub(super) struct Reads { pub(super) state: NodeId, pub(super) alias: Alias }

/// The value has the index of the node.
pub(super) struct MachineNode {
    pub(super) machine: Machine,
    pub(super) kind: Option<Kind>,
    /// The block that it has to be below, or for a pinned node the one that it is in.
    pub(super) control: usize,
    /// Those that change the memory before it, and the first block with that state.
    pub(super) after: Vec<usize>,
    pub(super) earliest: usize,
    pub(super) reads: Option<Reads>,
}

#[cfg(target_family = "wasm")]
fn drem() -> usize { crate::compiler::runtime::stubs::drem as usize }
#[cfg(target_family = "wasm")]
fn frem() -> usize { crate::compiler::runtime::stubs::frem as usize }

struct Matcher<'a> {
    g: &'a Graph,
    params: &'a [ArgLocation],
    nodes: Vec<Option<MachineNode>>,
    /// By ideal node: its value, once something needs it in a register.
    values: Vec<Option<V>>,
    todo: Vec<(NodeId, V)>,
    /// By ideal node of memory: the machine nodes that it needs, as far as they are known.
    stores: HashMap<NodeId, usize>,
    is_memory_known: Vec<bool>,
    memories: Vec<NodeId>,
    writers: HashMap<NodeId, Vec<Writer>>,
    /// The load that the node which is matched does itself.
    folded: Option<NodeId>,
    /// By ideal control node.
    block_of: Vec<usize>,
    /// Of each block.
    preds: Vec<Vec<usize>>,
}

pub(super) fn match_graph(g: &Graph, params: &[ArgLocation]) -> Result<Matched, Bailout> {
    let (order, successors) = find_blocks(g);
    let mut m = Matcher { g, params, nodes: vec![], values: vec![None; g.nodes.len()], todo: vec![], block_of: vec![usize::MAX; g.nodes.len()],
        stores: HashMap::default(), is_memory_known: vec![false; g.nodes.len()], memories: vec![], writers: HashMap::default(), folded: None, preds: vec![] };
    for (i, controls) in order.iter().enumerate() { for c in controls { m.block_of[c.idx()] = i; } }

    let mut blocks = vec![Block::default(); order.len()];
    let mut pinned = vec![vec![]; order.len()];
    let mut probabilities = vec![None; order.len()];
    for (i, controls) in order.iter().enumerate() {
        blocks[i].succs = successors[i].iter().map(|s| m.block_of[s.idx()]).collect();
        let first = controls[0];
        blocks[i].preds = match g.op(first) {
            Op::Start => vec![],
            op if op.is_region() => g.node(first).ins[1..].iter().map(|c| m.block_of[c.idx()]).collect(),
            _ => vec![m.block_of[g.input(first, 0).idx()]],
        };
        for &c in controls {
            let node = match g.op(c) {
                Op::If => {
                    if let Extra::Branch { probability, count } = g.node(c).extra {
                        if count > 0.0 || probability != 0.5 { probabilities[i] = Some(probability as f64); }
                    }
                    m.branch(g.input(c, 1))
                }
                Op::Return => {
                    let value = g.node(c).ins.get(2).map(|&v| m.register(v));
                    Machine::new(Inst::Return, None, value.into_iter().collect::<Uses>())
                }
                Op::Trap => {
                    let Extra::Trap(reason, state) = &g.node(c).extra else { unreachable!("{c:?} without a state") };
                    m.with_state(Machine::new(Inst::Trap(*reason), None, Uses::new()), c, state)
                }
                Op::SafePoint => {
                    let Extra::State(state) = &g.node(c).extra else { unreachable!("{c:?} without a state") };
                    m.with_state(Machine::new(Inst::SafePoint, None, Uses::new()), c, state)
                }
                Op::MemBar(bar) => Machine::new(Inst::MemBar(bar), None, Uses::new()),
                Op::Call => {
                    let (arguments, call) = m.call(c);
                    for a in arguments { pinned[i].push(m.add(a, None, i)); }
                    call
                }
                // The value of the call before is there.
                Op::Proj(Out::Control) => {
                    if let Some(v) = g.projection(g.input(c, 0), Out::Value) { pinned[i].push(m.pin(v, Inst::CallResult(g.ty(v).kind().ok_or("a result without a value")?), i)); }
                    continue;
                }
                Op::Proj(Out::Handler(_)) => {
                    if let Some(&v) = g.outs(c).iter().find(|&&o| g.op(o) == Op::CaughtException) { pinned[i].push(m.pin(v, Inst::CaughtException, i)); }
                    continue;
                }
                _ => continue,
            };
            let n = m.add(node, None, i);
            pinned[i].push(n);
            m.stores.insert(c, n);
            if matches!(g.op(c), Op::Call | Op::MemBar(_)) { m.writes(c, Alias::ALL, n, i); }
        }
        let last = controls[controls.len() - 1];
        if g.op(last) == Op::Call {
            if g.node(last).call().returns { probabilities[i] = Some(1.0 - LEAST_LIKELY); }
            if !g.node(last).call().is_followed() { pinned[i].push(m.add(Machine::new(Inst::Catch { returns: g.node(last).call().returns }, None, Uses::new()), None, i)); }
        } else if !matches!(g.op(last), Op::If | Op::Return | Op::Trap) {
            pinned[i].push(m.add(Machine::new(Inst::Jump, None, Uses::new()), None, i));
        }
    }
    m.preds = blocks.iter().map(|b| b.preds.clone()).collect();
    // What they need of the memory, which needs more values, and so on.
    for controls in &order {
        for &c in controls { if g.op(c).has_memory() { let n = m.stores[&c]; m.memory_before(n, g.input(c, MEMORY), Alias::ALL); } }
    }
    loop {
        if let Some((n, v)) = m.todo.pop() { m.match_value(n, v)?; }
        else if let Some(memory) = m.memories.pop() { m.match_memory(memory); }
        else { break; }
    }
    let writers = std::mem::take(&mut m.writers);
    let nodes: Vec<_> = m.nodes.into_iter().map(|n| n.expect("a value that is needed is matched")).collect();
    // First of all the phis and the arguments in registers, which are there from the start.
    for (i, n) in nodes.iter().enumerate() {
        match n.machine.inst {
            Inst::Param(place, _) if place.is_on_stack() => {
                let at = pinned[n.control].iter().position(|&p| !matches!(nodes[p].machine.inst, Inst::Param(..))).expect("an end");
                pinned[n.control].insert(at, i);
            }
            Inst::Phi | Inst::Param(..) => pinned[n.control].insert(0, i),
            _ => {}
        }
    }
    Ok(Matched { nodes, blocks, pinned, probabilities, writers })
}

/// PhaseCFG::build_cfg: for each block its control nodes, in reverse post-order, and the
/// first ones of its successors.
fn find_blocks(g: &Graph) -> (Vec<Vec<NodeId>>, Vec<Vec<NodeId>>) {
    let mut found: Vec<(Vec<NodeId>, Vec<NodeId>)> = vec![];
    let mut is_known = vec![false; g.nodes.len()];
    let explore = |first: NodeId| {
        let mut controls = vec![first];
        loop {
            let last = controls[controls.len() - 1];
            if matches!(g.op(last), Op::Return | Op::Trap) { return (controls, vec![]); }
            if g.op(last) == Op::Call && !g.node(last).call().is_followed() {
                let outs = (0..g.node(last).call().ways_to_handlers() as u32).map(Out::Handler);
                let normal = g.node(last).call().returns.then_some(Out::Control);
                let ways = normal.into_iter().chain(outs).map(|out| g.projection(last, out).expect("all ways behind a call")).collect();
                return (controls, ways);
            }
            let next: Vec<_> = g.outs(last).iter().copied().filter(|&u| g.op(u).is_cfg() && g.op(u) != Op::Root).collect();
            if g.op(last) == Op::If {
                let way = |which| *next.iter().find(|&&p| g.op(p) == Op::IfProj(which)).expect("both ways of a branch");
                return (controls, vec![way(true), way(false)]);
            }
            let [next] = next[..] else { unreachable!("control goes from {last:?} to {next:?}") };
            if g.op(next).is_region() { return (controls, vec![next]); }
            controls.push(next);
        }
    };
    // Depth first, with the next successor to visit.
    let mut stack = vec![(explore(g.start), 0)];
    while let Some(((_, successors), visited)) = stack.last_mut() {
        // The likely way is laid out last here, and so first in the end.
        let Some(&next) = successors.iter().rev().nth(*visited) else {
            found.push(stack.pop().expect("a block").0);
            continue;
        };
        *visited += 1;
        if !std::mem::replace(&mut is_known[next.idx()], true) { stack.push((explore(next), 0)); }
    }
    found.into_iter().rev().unzip()
}

/// PROB_UNLIKELY_MAG(5): that a call throws (Block::succ_prob of a Catch).
const LEAST_LIKELY: f64 = 1e-5;

fn as_immediate(v: Option<i64>) -> Option<i32> { v.and_then(|v| i32::try_from(v).ok()) }

impl Matcher<'_> {
    fn add(&mut self, machine: Machine, kind: Option<Kind>, control: usize) -> usize {
        self.nodes.push(Some(MachineNode { machine, kind, control, after: vec![], earliest: 0, reads: None }));
        self.nodes.len() - 1
    }
    /// The value of an ideal node that stays where it is.
    fn pin(&mut self, n: NodeId, inst: Inst, block: usize) -> usize {
        let v = V(self.nodes.len() as u32);
        self.values[n.idx()] = Some(v);
        let kind = self.g.ty(n).kind();
        self.add(Machine::new(inst, Some(v), Uses::new()), kind, block)
    }

    /// `node` changes a part of the memory that is an input of the ideal node `n`.
    fn writes(&mut self, n: NodeId, alias: Alias, node: usize, block: usize) {
        for state in self.states(self.g.input(n, MEMORY), alias) { self.writers.entry(state).or_default().push(Writer { alias, node: Some(node), block }); }
    }
    /// What a state of the memory consists of: itself, or the parts of a merge.
    fn states(&self, memory: NodeId, alias: Alias) -> Vec<NodeId> {
        if self.g.op(memory) != Op::MergeMem { return vec![memory]; }
        if alias != Alias::ALL { return vec![self.g.memory_at(memory, alias)]; }
        self.g.node(memory).ins[1..].iter().copied().filter(|m| m.is_some()).collect()
    }
    /// The machine node `n` comes behind what made this state of the memory.
    fn memory_before(&mut self, n: usize, memory: NodeId, alias: Alias) {
        for state in self.states(memory, alias) {
            let maker = match self.g.op(state) { Op::Proj(_) => self.g.input(state, 0), _ => state };
            // The start of the way behind a call that ends its block.
            let way = match self.g.op(state) {
                Op::Proj(Out::HandlerMemory(i)) => Some(Out::Handler(i)),
                Op::Proj(Out::Memory) if self.g.op(maker) == Op::Call && !self.g.node(maker).call().is_followed() => Some(Out::Control),
                _ => None,
            };
            let (after, block) = match self.g.op(maker) {
                _ if way.is_some() => (None, self.block_of[self.g.projection(maker, way.expect("a way")).expect("all ways behind a call").idx()]),
                Op::Phi => (None, self.block_of[self.g.input(maker, 0).idx()]),
                Op::Store(..) => (Some(self.store(maker)), self.block_of[self.g.input(maker, CONTROL).idx()]),
                Op::Start => (None, 0),
                _ => (Some(self.stores[&maker]), self.block_of[maker.idx()]),
            };
            if !std::mem::replace(&mut self.is_memory_known[state.idx()], true) { self.memories.push(state); }
            let node = self.nodes[n].as_mut().expect("a node that is there");
            node.after.extend(after);
            // They dominate each other.
            node.earliest = node.earliest.max(block);
        }
    }
    fn store(&mut self, n: NodeId) -> usize {
        if let Some(&node) = self.stores.get(&n) { return node; }
        let g = self.g;
        let Op::Store(cell, alias) = g.op(n) else { unreachable!("{n:?} isn't a store") };
        let block = self.block_of[g.input(n, CONTROL).idx()];
        let (address, mut uses) = self.address(n);
        let value = g.input(n, VALUE);
        let imm = g.ty(value).constant_bits().filter(|_| !cell.kind().is_float()).and_then(|bits| as_immediate(Some(bits as i64)));
        if imm.is_none() { uses.push(self.register(value)); }
        let node = self.add(Machine::new(Inst::Store(cell, address, imm), None, uses), None, block);
        self.stores.insert(n, node);
        self.writes(n, alias, node, block);
        node
    }
    /// The stores behind a state of the memory.
    fn match_memory(&mut self, state: NodeId) {
        let g = self.g;
        match g.op(state) {
            Op::Phi => {
                let Type::Memory(alias) = g.node(state).declared else { unreachable!("{state:?} isn't memory") };
                let region = g.input(state, 0);
                for i in 1..g.node(state).ins.len() {
                    let block = self.block_of[g.input(region, i).idx()];
                    // At the end of the path that it comes from.
                    for from in self.states(g.input(state, i), alias) {
                        self.writers.entry(from).or_default().push(Writer { alias, node: None, block });
                        if !std::mem::replace(&mut self.is_memory_known[from.idx()], true) { self.memories.push(from); }
                    }
                }
            }
            Op::Store(_, alias) => { let node = self.store(state); self.memory_before(node, g.input(state, MEMORY), alias); }
            _ => {}
        }
    }

    /// The parts of an address that an instruction can compute itself (indOffset and its like).
    fn address(&mut self, n: NodeId) -> (Address, Vec<Operand>) {
        let g = self.g;
        let (base, mut offset) = (g.input(n, BASE), g.input(n, OFFSET));
        let mut address = Address { base: base.is_some(), index: false, is_int: false, scale: 0, disp: 0 };
        let mut uses: Vec<_> = base.is_some().then(|| self.register(base)).into_iter().collect();
        // One that needs more bits is in a register (immL32).
        if let Some(c) = g.constant(offset).filter(|&c| !base.is_some() || i32::try_from(c).is_ok()) { return (Address { disp: c, ..address }, uses); }
        if let (Op::Add(_), Some(c)) = (g.op(offset), as_immediate(g.constant(g.input(offset, 2)))) { (offset, address.disp) = (g.input(offset, 1), c as i64); }
        if let (Op::Shl(_), Some(c @ 1..=3)) = (g.op(offset), g.constant(g.input(offset, 2))) { (offset, address.scale) = (g.input(offset, 1), c as u8); }
        if g.op(offset) == Op::Convert(Kind::Int, Kind::Long) && g.ty(offset).as_range().is_some_and(|r| r.lo >= 0) { (offset, address.is_int) = (g.input(offset, 1), true); }
        address.index = true;
        uses.push(self.register(offset));
        (address, uses)
    }

    #[cfg(target_family = "wasm")]
    fn call(&mut self, n: NodeId) -> (Vec<Machine>, Machine) {
        let data = self.g.node(n).call();
        let uses: Uses = self.g.node(n).ins[data.args.clone()].iter().map(|&a| self.register(a)).collect();
        let machine = Machine { handlers: data.handlers.clone(), ..Machine::new(Inst::Call(data.callee), None, uses) };
        (vec![], self.with_state(machine, n, &data.state))
    }
    /// Matcher::match_sfpt: what puts arguments on the stack, and the call.
    #[cfg(target_arch = "x86_64")]
    fn call(&mut self, n: NodeId) -> (Vec<Machine>, Machine) {
        let g = self.g;
        let data = g.node(n).call();
        let mut args = g.node(n).ins[data.args.clone()].to_vec();
        let (mut on_stack, mut places, mut uses) = (vec![], vec![], vec![]);
        if let Callee::Java(_) | Callee::ArrayCopy(_) = data.callee {
            let member = matches!(data.callee, Callee::Java(CallTarget::LinkTo { .. })).then(|| args.pop().expect("a MemberName"));
            let types: Vec<_> = args.iter().map(|&a| g.ty(a).kind().map_or(BasicType::Void, |k| k.basic_type())).collect();
            for (&arg, place) in args.iter().zip(java_calling_convention(&types).0) {
                let value = self.register(arg);
                match place {
                    ArgLocation::Int(r) => { uses.push(value); places.push(RegMask::int(r)); }
                    ArgLocation::Float(x) => { uses.push(value); places.push(RegMask::float(x)); }
                    ArgLocation::Stack(i) => on_stack.push(Machine::new(Inst::StoreArgument(i), None, Uses::from_iter([value]))),
                }
            }
            if let Some(member) = member { uses.push(self.register(member)); places.push(RegMask::int(LINK_TO_MEMBER)); }
        } else {
            uses.extend(args.iter().map(|&a| self.register(a)));
            let (rax, others) = (RegMask::int(Reg::Rax), RegMask::INT.without(RegMask::int(Reg::Rax)));
            match data.callee {
                Callee::CompareAndSet(_) => places = vec![others, others, rax, others],
                Callee::CopyElements(_) => places = COPY_PLACES.iter().map(|&r| RegMask::int(r)).collect(),
                Callee::ArraysEqual { .. } => places = EQUAL_PLACES.iter().map(|&r| RegMask::int(r)).collect(),
                Callee::ArrayHash(_) => places = HASH_PLACES.iter().map(|&r| RegMask::int(r)).collect(),
                Callee::Sort { .. } => places = SORT_PLACES[..args.len()].iter().map(|&r| RegMask::int(r)).collect(),
                Callee::GetAndUpdate(..) => places = vec![others, others, rax],
                _ => {}
            }
        }
        let machine = Machine { places, handlers: data.handlers.clone(), ..Machine::new(Inst::Call(data.callee), None, uses) };
        (on_stack, self.with_state(machine, n, &data.state))
    }

    /// The value of a node in a register.
    fn register(&mut self, n: NodeId) -> Operand {
        if let Some(v) = self.values[n.idx()] { return Operand::Value(v); }
        let v = V(self.nodes.len() as u32);
        self.nodes.push(None);
        self.values[n.idx()] = Some(v);
        self.todo.push((n, v));
        Operand::Value(v)
    }

    /// With the values of the interpreter's frames.
    fn with_state(&mut self, mut machine: Machine, n: NodeId, activations: &[Activation]) -> Machine {
        let node = self.g.node(n);
        let mut objects = vec![];
        for a in activations {
            // Of an object that isn't there nothing is locked (BoxLockNode::is_eliminated).
            let is_missing = |i: &usize| matches!(self.g.node(node.ins[*i]).extra, Extra::Object(_));
            let lock = a.lock.filter(|i| !is_missing(i)).map(|i| { machine.uses.push(self.register(node.ins[i])); machine.uses.len() - 1 });
            let mut value = |i: usize| self.state_value(&mut machine, &mut objects, node.ins[i]);
            let locals = a.locals.clone().map(&mut value).collect();
            let stack = a.stack.clone().filter_map(&mut value).collect();
            let locked = a.lock.iter().copied().chain(a.monitors.clone()).filter(is_missing).map(|i| {
                let Some((_, StateValue::Object(object))) = value(i) else { unreachable!("an object that isn't there") };
                (Some(i) == a.lock, object)
            }).collect();
            machine.state.push(Scope { method: a.method, bci: a.bci, resume: a.resume, lock, locals, stack, locked });
        }
        machine
    }

    /// Compile::FillLocArray and Process_OopMap_Node. `objects`: the nodes of those that the
    /// machine node has.
    fn state_value(&mut self, machine: &mut Machine, objects: &mut Vec<NodeId>, v: NodeId) -> Option<(BasicType, StateValue)> {
        let g = self.g;
        let ty = g.ty(v).kind()?.basic_type();
        if let Extra::Object(object) = &g.node(v).extra {
            if let Some(known) = objects.iter().position(|&o| o == v) { return Some((ty, StateValue::Object(known))); }
            let at = objects.len();
            objects.push(v);
            machine.objects.push(ObjectState { class: object.class, length: object.length, fields: vec![], cache: object.cache });
            for (i, &field) in object.fields.iter().enumerate() {
                // One that is never read again has no value.
                let Some((ty, value)) = self.state_value(machine, objects, g.input(v, 1 + i)) else { continue };
                machine.objects[at].fields.push((field, ty, value));
            }
            return Some((ty, StateValue::Object(at)));
        }
        Some((ty, match g.ty(v).constant_bits() {
            Some(bits) => StateValue::Constant(bits),
            None => {
                machine.uses.push(self.register(v));
                StateValue::Use(machine.uses.len() - 1)
            }
        }))
    }

    /// A comparison, with its operands.
    fn comparison(&mut self, cmp: NodeId) -> (Comparison, Vec<Operand>) {
        let (x, y) = (self.g.input(cmp, 1), self.g.input(cmp, 2));
        let of = match self.g.op(cmp) {
            Op::Cmp(num) if !num.is_float() => Compared::Signed { w: num.has_64_bits() },
            Op::CmpU(num) => Compared::Unsigned { w: num.has_64_bits() },
            Op::Cmp(num) => Compared::Float { double: num.has_64_bits() },
            // A value that is 0 or 1, with 0.
            _ => return self.bits(cmp, false).unwrap_or_else(|| (Comparison { of: Compared::Signed { w: false }, with: With::Immediate(0) }, vec![self.register(cmp)])),
        };
        if let Compared::Float { .. } = of {
            return match self.g.ty(y).constant_bits() {
                Some(bits) => (Comparison { of, with: With::Constant(bits) }, vec![self.register(x)]),
                None => (Comparison { of, with: With::Register }, vec![self.register(x), self.register(y)]),
            };
        }
        let imm = as_immediate(self.g.ty(y).constant_bits().map(|bits| bits as i64));
        if let (Some(0), Compared::Signed { w }) = (imm, of) {
            if let Some(bits) = self.bits(x, w) { return bits; }
        }
        match imm {
            Some(imm) => (Comparison { of, with: With::Immediate(imm) }, vec![self.register(x)]),
            None => (Comparison { of, with: With::Register }, vec![self.register(x), self.register(y)]),
        }
    }

    /// testI_reg_imm: `x` with 0, if it is what two values have in common and nothing else needs it.
    fn bits(&mut self, x: NodeId, w: bool) -> Option<(Comparison, Vec<Operand>)> {
        if !matches!(self.g.op(x), Op::And(_)) || !self.g.has_one_user(x) { return None; }
        let (a, b) = (self.g.input(x, 1), self.g.input(x, 2));
        Some(match as_immediate(self.g.constant(b)) {
            Some(mask) => (Comparison { of: Compared::Bits { w }, with: With::Immediate(mask) }, vec![self.register(a)]),
            None => (Comparison { of: Compared::Bits { w }, with: With::Register }, vec![self.register(a), self.register(b)]),
        })
    }

    fn branch(&mut self, condition: NodeId) -> Machine {
        let (test, compared) = match self.g.op(condition) { Op::Bool(test) => (test, self.g.input(condition, 1)), _ => (Test::Ne, condition) };
        let (comparison, uses) = self.comparison(compared);
        Machine::new(Inst::Branch(comparison, test), None, uses)
    }

    /// Matcher::ReduceInst
    fn match_value(&mut self, n: NodeId, v: V) -> Result<(), Bailout> {
        let node = self.g.node(n);
        let num = self.g.ty(n).kind().ok_or("a value that isn't a number")?;
        let (inst, uses) = self.tile(n, num)?;
        let load = if matches!(node.op, Op::Load(..)) { Some(n) } else { self.folded.take() };
        let control = load.unwrap_or(n);
        let control = self.g.node(control).ins.first().filter(|c| c.is_some()).map_or(0, |c| self.block_of[c.idx()]);
        self.nodes[v.idx()] = Some(MachineNode { machine: Machine::new(inst, Some(v), uses), kind: Some(num), control, after: vec![], earliest: 0, reads: None });
        if let Some((load, alias)) = load.and_then(|l| if let Op::Load(_, alias) = self.g.op(l) { Some((l, alias)) } else { None }) {
            let state = self.g.memory_at(self.g.input(load, MEMORY), alias);
            self.memory_before(v.idx(), state, alias);
            self.nodes[v.idx()].as_mut().expect("just made").reads = Some(Reads { state, alias: self.g.part_of(alias) });
        }
        Ok(())
    }

    /// An instruction for `x` and what `load` gives, if that is a load for nothing else.
    fn with_memory(&mut self, op: MemoryOp, x: NodeId, load: NodeId) -> Option<(Inst, Vec<Operand>)> {
        let is_right = |cell| match op {
            MemoryOp::Alu { w, .. } | MemoryOp::Mul { w } => cell == if w { Cell::Long } else { Cell::Int },
            MemoryOp::Float { double, .. } => cell == if double { Cell::Double } else { Cell::Float },
        };
        // WebAssembly has no such instructions.
        if cfg!(target_family = "wasm") { return None; }
        let Op::Load(cell, alias) = self.g.op(load) else { return None };
        if !is_right(cell) || !self.g.has_one_user(load) || !self.is_known_before_writers(x, self.g.memory_at(self.g.input(load, MEMORY), alias), alias) { return None; }
        self.folded = Some(load);
        let x = self.register(x);
        let (address, uses) = self.address(load);
        Some((Inst::WithMemory(op, address), std::iter::once(x).chain(uses).collect()))
    }
    /// Whether `x` can be computed before anything that comes behind this state of the memory. A
    /// load of that state has to be done before them.
    fn is_known_before_writers(&self, x: NodeId, state: NodeId, alias: Alias) -> bool {
        const MOST: usize = 40;
        let g = self.g;
        let only_reads = |&u: &NodeId| matches!(g.op(u), Op::Load(..) | Op::Trap | Op::Return | Op::SafePoint);
        if g.outs(state).iter().all(|u| only_reads(u) || g.op(*u) == Op::MergeMem && g.outs(*u).iter().all(only_reads)) { return true; }
        let (mut todo, mut seen) = (vec![x], vec![]);
        while let Some(n) = todo.pop() {
            if !n.is_some() || seen.contains(&n) { continue; }
            if seen.len() == MOST { return false; }
            seen.push(n);
            match g.op(n) {
                Op::Con | Op::Param(_) | Op::Thread => {}
                Op::Load(..) if g.memory_at(g.input(n, MEMORY), alias) != state => return false,
                Op::Load(..) => todo.extend([g.input(n, BASE), g.input(n, OFFSET)]),
                Op::Phi => if !self.is_reached_before_writers(self.block_of[g.input(n, 0).idx()], state) { return false; },
                Op::Proj(_) | Op::CaughtException => return false,
                _ => todo.extend(g.node(n).ins[1..].iter().copied()),
            }
        }
        true
    }
    /// Whether no way from where the state of the memory starts to `block` leads past something
    /// that changes a part of it.
    fn is_reached_before_writers(&self, block: usize, state: NodeId) -> bool {
        let g = self.g;
        let maker = match g.op(state) { Op::Proj(_) => g.input(state, 0), _ => state };
        let start = self.block_of[match g.op(maker) { Op::Phi => g.input(maker, 0), Op::Store(..) => g.input(maker, CONTROL), _ => maker }.idx()];
        // At a phi it starts with the block, like the value of another phi there.
        if block == start { return g.op(state) == Op::Phi; }
        let mut is_before = vec![false; self.preds.len()];
        is_before[start] = true;
        let mut todo = vec![block];
        while let Some(b) = todo.pop() { if !std::mem::replace(&mut is_before[b], true) { todo.extend(&self.preds[b]); } }
        let changes_before = |user: NodeId, memory: NodeId| match g.op(user) {
            Op::Load(..) | Op::Trap | Op::Return | Op::SafePoint => false,
            // At the end of the ways that it comes from.
            Op::Phi => (1..g.node(user).ins.len()).any(|i| g.input(user, i) == memory && is_before[self.block_of[g.input(g.input(user, 0), i).idx()]]),
            Op::Store(..) => is_before[self.block_of[g.input(user, CONTROL).idx()]],
            // A merge of merges isn't looked into.
            Op::MergeMem => true,
            _ => is_before[self.block_of[user.idx()]],
        };
        g.outs(state).iter().all(|&user| if g.op(user) == Op::MergeMem { g.outs(user).iter().all(|&u| !changes_before(u, user)) } else { !changes_before(user, state) })
    }
    /// The same with either of the operands from memory, if they can be exchanged.
    fn with_memory_of_either(&mut self, op: MemoryOp, x: NodeId, y: NodeId) -> Option<(Inst, Vec<Operand>)> {
        self.with_memory(op, x, y).or_else(|| self.with_memory(op, y, x))
    }

    fn tile(&mut self, n: NodeId, num: Kind) -> Result<(Inst, Vec<Operand>), Bailout> {
        let g = self.g;
        let (x, y) = (g.input(n, 1), g.input(n, 2));
        let folded = match g.op(n) {
            Op::Add(_) | Op::Mul(_) | Op::And(_) | Op::Or(_) | Op::Xor(_) | Op::Sub(_) | Op::Div(_) if g.ty(y).is_constant() || g.ty(x).is_constant() => None,
            op @ (Op::Add(_) | Op::And(_) | Op::Or(_) | Op::Xor(_)) if num.is_integer() => {
                let op = match op { Op::Add(_) => Alu::Add, Op::And(_) => Alu::And, Op::Or(_) => Alu::Or, _ => Alu::Xor };
                self.with_memory_of_either(MemoryOp::Alu { w: num.has_64_bits(), op }, x, y)
            }
            Op::Sub(_) if num.is_integer() => self.with_memory(MemoryOp::Alu { w: num.has_64_bits(), op: Alu::Sub }, x, y),
            Op::Mul(_) if num.is_integer() => self.with_memory_of_either(MemoryOp::Mul { w: num.has_64_bits() }, x, y),
            op @ (Op::Add(_) | Op::Mul(_)) => {
                let op = if matches!(op, Op::Add(_)) { Sse::Add } else { Sse::Mul };
                self.with_memory_of_either(MemoryOp::Float { double: num.has_64_bits(), op }, x, y)
            }
            op @ (Op::Sub(_) | Op::Div(_)) if num.is_float() => {
                let op = if matches!(op, Op::Sub(_)) { Sse::Sub } else { Sse::Div };
                self.with_memory(MemoryOp::Float { double: num.has_64_bits(), op }, x, y)
            }
            _ => None,
        };
        if let Some(folded) = folded { return Ok(folded); }
        let (w, double) = (num.has_64_bits(), num.has_64_bits());
        let imm = as_immediate(g.constant(y));
        let alu = |op| Inst::Alu { w, op };
        Ok(match g.op(n) {
            Op::Con => (Inst::Con(g.ty(n)), vec![]),
            Op::Param(i) => (Inst::Param(self.params[i as usize], num), vec![]),
            Op::Load(cell, _) => { let (address, uses) = self.address(n); (Inst::Load(cell, address), uses) }
            // Its 32 bits are the address.
            Op::LoadKlass => (Inst::Load(Cell::Int, Address { base: true, index: false, is_int: false, scale: 0, disp: offset_of!(Oop, klass) as i64 }), vec![self.register(x)]),
            Op::LoadSuper(depth) => {
                let disp = (offset_of!(ClassFile, primary_supers) + size_of::<usize>() * depth as usize) as i64;
                (Inst::Load(Cell::Raw, Address { base: true, index: false, is_int: false, scale: 0, disp }), vec![self.register(x)])
            }
            Op::ArrayLength => (Inst::Load(Cell::Int, Address { base: true, index: false, is_int: false, scale: 0, disp: offset_of!(Oop, len) as i64 }), vec![self.register(x)]),
            Op::IsInstance => match g.ty(y) {
                Type::Raw(Some(class)) => (Inst::IsInstance(Some(class as *const _)), vec![self.register(x)]),
                _ => (Inst::IsInstance(None), vec![self.register(x), self.register(y)]),
            },
            Op::Phi => (Inst::Phi, g.node(n).ins[1..].iter().map(|&i| self.register(i)).collect()),
            Op::Add(_) if num.is_integer() => self.add_tile(x, y, imm, w),
            Op::Sub(_) if num.is_integer() && g.constant(x) == Some(0) => (Inst::Neg { w }, vec![self.register(y)]),
            Op::Sub(_) if num.is_integer() => (alu(Alu::Sub), vec![self.register(x), self.register(y)]),
            Op::Mul(_) if num.is_integer() => match imm {
                Some(imm) => (Inst::MulImm { w, imm }, vec![self.register(x)]),
                None => (Inst::Mul { w }, vec![self.register(x), self.register(y)]),
            },
            Op::MulHi => (Inst::MulHigh, vec![self.register(x), self.register(y)]),
            Op::Div(_) | Op::Rem(_) if num.is_integer() => {
                let can_be = |v: NodeId, value: i64| g.ty(v).as_range().is_none_or(|r| r.lo <= value && value <= r.hi);
                let can_overflow = can_be(x, num.min()) && can_be(y, -1);
                let inst = if matches!(g.op(n), Op::Div(_)) { Inst::Divide { w, can_overflow } } else { Inst::Remainder { w, can_overflow } };
                (inst, vec![self.register(x), self.register(y)])
            }
            Op::And(_) => match (g.constant(y), imm) {
                (Some(0xff), _) => (Inst::Extend(Extension::Zero8), vec![self.register(x)]),
                (Some(0xffff), _) => (Inst::Extend(Extension::Zero16), vec![self.register(x)]),
                (Some(0xffff_ffff), _) => (Inst::Extend(Extension::Zero32), vec![self.register(x)]),
                (_, Some(imm)) => (Inst::AluImm { w, op: Alu::And, imm }, vec![self.register(x)]),
                _ => (alu(Alu::And), vec![self.register(x), self.register(y)]),
            },
            op @ (Op::Or(_) | Op::Xor(_)) => {
                let op = if matches!(op, Op::Or(_)) { Alu::Or } else { Alu::Xor };
                match imm {
                    Some(imm) => (Inst::AluImm { w, op, imm }, vec![self.register(x)]),
                    None => (alu(op), vec![self.register(x), self.register(y)]),
                }
            }
            op @ (Op::Shl(_) | Op::Shr(_) | Op::Ushr(_)) => {
                let kind = match op { Op::Shl(_) => ShiftKind::Shl, Op::Shr(_) => ShiftKind::Sar, _ => ShiftKind::Shr };
                match g.constant(y).map(|c| (c as u32 & (num.bits() - 1)) as u8) {
                    Some(count @ (16 | 24)) if op == Op::Shr(Kind::Int) && g.op(x) == Op::Shl(Kind::Int) && g.constant(g.input(x, 2)) == Some(count as i64) => {
                        let extension = if count == 24 { Extension::Signed8 } else { Extension::Signed16 };
                        (Inst::Extend(extension), vec![self.register(g.input(x, 1))])
                    }
                    Some(count) => (Inst::ShiftImm { w, kind, count }, vec![self.register(x)]),
                    None => (Inst::Shift { w, kind }, vec![self.register(x), self.register(y)]),
                }
            }
            Op::Rem(_) => (Inst::Math(if double { drem() } else { frem() }), vec![self.register(x), self.register(y)]),
            Op::Math(function) => (Inst::Math(function), g.node(n).ins[1..].iter().map(|&i| self.register(i)).collect()),
            Op::Sqrt => (Inst::Sqrt, vec![self.register(x)]),
            Op::Round(mode) => (Inst::Round(mode), vec![self.register(x)]),
            Op::Abs(_) => (if num.is_float() { Inst::FloatAbs { double } } else { Inst::Abs { w } }, vec![self.register(x)]),
            op @ (Op::Min(_) | Op::Max(_)) => (Inst::MinMax { w, is_max: matches!(op, Op::Max(_)) }, vec![self.register(x), self.register(y)]),
            Op::Bits(op, of) => {
                let w = of.has_64_bits();
                let inst = match op {
                    BitOp::LeadingZeros => Inst::CountBits { w, op: CountBits::LeadingZeros },
                    BitOp::TrailingZeros => Inst::CountBits { w, op: CountBits::TrailingZeros },
                    BitOp::Count => Inst::CountBits { w, op: CountBits::Ones },
                    BitOp::ReverseBytes => Inst::ReverseBytes { w },
                };
                (inst, vec![self.register(x)])
            }
            Op::Move(from, _) => (Inst::Move { from }, vec![self.register(x)]),
            Op::Thread => (Inst::Thread, vec![]),
            op @ (Op::Add(_) | Op::Sub(_) | Op::Mul(_) | Op::Div(_)) => {
                let op = match op { Op::Add(_) => Sse::Add, Op::Sub(_) => Sse::Sub, Op::Mul(_) => Sse::Mul, _ => Sse::Div };
                match g.ty(y).constant_bits() {
                    Some(bits) => (Inst::FloatCon { double, op, bits }, vec![self.register(x)]),
                    None => (Inst::Float { double, op }, vec![self.register(x), self.register(y)]),
                }
            }
            Op::Neg(_) => (Inst::FloatNeg { double }, vec![self.register(x)]),
            Op::Convert(from, to) => {
                let inst = match (from, to) {
                    // The upper half of the register is 0 already, as for an Address.
                    (Kind::Int, Kind::Long) if g.ty(n).as_range().is_some_and(|r| r.lo >= 0) => Inst::Copy(num),
                    (Kind::Int, Kind::Long) => Inst::Extend(Extension::Signed32),
                    (Kind::Long, Kind::Int) => Inst::Extend(Extension::Zero32),
                    (Kind::Int | Kind::Long, _) => Inst::IntToFloat { w: from.has_64_bits(), double },
                    (_, Kind::Int | Kind::Long) => Inst::FloatToInt { w, double: from.has_64_bits() },
                    _ => Inst::FloatToFloat { double: from.has_64_bits() },
                };
                (inst, vec![self.register(x)])
            }
            Op::Cmp(_) | Op::CmpU(_) => {
                let (comparison, uses) = self.comparison(n);
                (Inst::Order(comparison), uses)
            }
            Op::Bool(test) => {
                let (comparison, uses) = self.comparison(x);
                (Inst::Set(comparison, test), uses)
            }
            Op::Cast(_) => (Inst::Copy(num), vec![self.register(x)]),
            Op::Vector(op) => {
                let kind = match op { VectorOp::First | VectorOp::Upper => g.ty(x).kind(), _ => Some(num) }.ok_or("a vector without a kind")?;
                let from = if let VectorOp::Convert { .. } = op { g.ty(x).kind() } else { None };
                let inst = from.map_or(Inst::Vector(op, kind), |from| Inst::ConvertVector { from, to: num, signed: matches!(op, VectorOp::Convert { signed: true }) });
                (inst, g.node(n).ins[1..].iter().map(|&i| self.register(i)).collect())
            }
            Op::CMove(_) => {
                let (test, compared) = match g.op(x) { Op::Bool(test) => (test, g.input(x, 1)), _ => (Test::Ne, x) };
                let (comparison, uses) = self.comparison(compared);
                let (mut no, mut yes, mut test) = (y, g.input(n, 3), test);
                // Of numbers that aren't ordered two moves take the second one (cmovI_regUCF2_eq).
                if let (Compared::Float { .. }, Test::Eq) = (comparison.of, test) { (no, yes, test) = (yes, no, Test::Ne); }
                (Inst::Choose(num, comparison, test), [self.register(no), self.register(yes)].into_iter().chain(uses).collect())
            }
            op => unreachable!("{op:?} has no value"),
        })
    }

    /// With an address computation, that takes in a shift and a constant.
    fn add_tile(&mut self, x: NodeId, y: NodeId, imm: Option<i32>, w: bool) -> (Inst, Vec<Operand>) {
        let g = self.g;
        let scaled = |n: NodeId| match g.op(n) {
            Op::Shl(_) if g.has_one_user(n) => g.constant(g.input(n, 2)).filter(|c| (1..=3).contains(c)).map(|c| (g.input(n, 1), c as u8)),
            _ => None,
        };
        let sum = |x: NodeId, y: NodeId| match (scaled(x), scaled(y)) {
            (_, Some((index, scale))) => (x, index, scale),
            (Some((index, scale)), None) => (y, index, scale),
            _ => (x, y, 0),
        };
        if let Some(disp) = imm {
            if let (Op::Add(_), true, false) = (g.op(x), g.has_one_user(x), g.ty(g.input(x, 2)).is_constant()) {
                let (base, index, scale) = sum(g.input(x, 1), g.input(x, 2));
                return (Inst::Lea { w, scale, disp }, vec![self.register(base), self.register(index)]);
            }
            return (Inst::AddImm { w, imm: disp }, vec![self.register(x)]);
        }
        match sum(x, y) {
            (x, y, 0) => (Inst::Add { w }, vec![self.register(x), self.register(y)]),
            (base, index, scale) => (Inst::Lea { w, scale, disp: 0 }, vec![self.register(base), self.register(index)]),
        }
    }
}
