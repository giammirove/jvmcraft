//! From scheduled machine nodes to WebAssembly. There are no registers to allocate: that is up to the
//! browser.

use super::graph::{Bar, Callee, Cell, Test, VectorOp};
use super::machine::*;
use super::new_objects;
use super::types::{Kind, Lane, Type};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::operations::{Alu, CountBits, ShiftKind, Sse};
use crate::compiler::asm::wasm::{Access, Atomic, Function, Local, Op, Simd, Truncate, ValType};
use crate::compiler::bit_set::BitSet;
use crate::compiler::ci::intrinsics::{Rounding, Update};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::code::nmethod::{CompiledCode, DebugInfo, FrameState, ObjectValue, Resume, ValueSource};
use crate::compiler::runtime::stubs::{self, ArgLocation};
use crate::compiler::runtime::vm_calls::VmCall;
use crate::compiler::runtime::Environment;
use crate::compiler::wasm::blocks::Blocks;
use crate::compiler::wasm::liveness::{self, Call, Liveness};
use crate::compiler::wasm::macro_assembler::*;
use crate::compiler::Bailout;
use crate::compiler::ci::call_site::CallTarget;
use crate::runtime::arraycopy::{copy_references, generic_arraycopy};
use crate::runtime::types::{array_base_offset, ElemType};

/// The scheduled code with a number for each instruction: that of its value, if it has one.
struct Numbered<'a> {
    code: &'a MachineCode,
    /// The blocks that can be reached, in the order of the code.
    order: Vec<usize>,
    numbers: Vec<Vec<usize>>,
    /// By number: the block and the position in it.
    places: Vec<(usize, usize)>,
    /// By number: a constant that each use makes anew.
    is_constant: Vec<bool>,
}

impl<'a> Numbered<'a> {
    fn new(code: &'a MachineCode) -> Self {
        let mut is_reached = vec![false; code.blocks.len()];
        is_reached[0] = true;
        // Reverse post-order: but for loops, all that goes to a block comes before it.
        for b in 0..code.blocks.len() { if is_reached[b] { for &s in &code.blocks[b].succs { is_reached[s] = true; } } }
        let order: Vec<_> = (0..code.blocks.len()).filter(|&b| is_reached[b]).collect();
        let mut n = Numbered { code, order, numbers: vec![vec![]; code.blocks.len()], places: vec![(0, 0); code.kinds.len()], is_constant: vec![false; code.kinds.len()] };
        for &b in &n.order {
            for (at, m) in code.blocks[b].code.iter().enumerate() {
                let number = m.def.and_then(|d| d.value()).map_or(n.places.len(), |v| v.idx());
                if number == n.places.len() { n.places.push((b, at)); n.is_constant.push(false); } else { n.places[number] = (b, at); }
                n.numbers[b].push(number);
                n.is_constant[number] = matches!(m.inst, Inst::Con(_) | Inst::Thread);
            }
        }
        // The collector has to see those that are in a state.
        for m in n.order.iter().flat_map(|&b| &code.blocks[b].code) {
            for v in m.uses[m.operands..].iter().filter_map(|u| u.value()) { if code.kinds[v.idx()] == Kind::Ref { n.is_constant[v.idx()] = false; } }
        }
        n
    }
    fn machine(&self, number: usize) -> &'a Machine { let (b, at) = self.places[number]; &self.code.blocks[b].code[at] }
    fn variables(&self, uses: &[Operand]) -> Vec<usize> { uses.iter().filter_map(|u| u.value()).map(|v| v.idx()).filter(|&v| !self.is_constant[v]).collect() }
    fn last(&self, block: usize) -> &'a Machine { self.code.blocks[block].code.last().expect("the end of a block") }
    /// By phi of the block that this one goes to: what it gets from here.
    fn phi_operands(&self, block: usize) -> Vec<(V, V)> {
        let blocks = &self.code.blocks;
        if self.last(block).inst != Inst::Jump { return vec![]; }
        let to = blocks[block].succs[0];
        let from = blocks[to].preds.iter().position(|&p| p == block).expect("a predecessor");
        blocks[to].code.iter().filter(|m| m.inst == Inst::Phi).map(|m| (m.def.and_then(|d| d.value()).expect("a value"), m.uses[from].value().expect("a value"))).collect()
    }
}

impl liveness::Method for Numbered<'_> {
    fn order(&self) -> &[usize] { &self.order }
    fn blocks(&self) -> usize { self.code.blocks.len() }
    fn values(&self) -> usize { self.places.len() }
    fn preds(&self, block: usize) -> Vec<usize> { self.code.blocks[block].preds.iter().copied().filter(|p| self.order.binary_search(p).is_ok()).collect() }
    fn succs(&self, block: usize) -> Vec<usize> { self.code.blocks[block].succs.clone() }
    fn phis(&self, block: usize) -> Vec<usize> {
        self.numbers[block].iter().copied().filter(|&n| self.machine(n).inst == Inst::Phi).collect()
    }
    fn instrs(&self, block: usize) -> Vec<usize> {
        let (_, instrs) = self.numbers[block].split_last().expect("the end of a block");
        instrs.iter().copied().filter(|&n| self.machine(n).inst != Inst::Phi && !self.is_constant[n]).collect()
    }
    fn operands(&self, instr: usize) -> Vec<usize> { let m = self.machine(instr); self.variables(&m.uses[..m.operands]) }
    fn state(&self, instr: usize) -> Vec<usize> { let m = self.machine(instr); self.variables(&m.uses[m.operands..]) }
    fn end(&self, block: usize) -> Vec<usize> {
        let m = self.last(block);
        let mut all = self.variables(&m.uses[..m.operands]);
        all.extend(self.phi_operands(block).iter().map(|(_, v)| v.idx()).filter(|&v| !self.is_constant[v]));
        all
    }
    fn end_state(&self, block: usize) -> Vec<usize> { let m = self.last(block); self.variables(&m.uses[m.operands..]) }
    fn polls(&self, _block: usize) -> bool { false }
    fn is_reference(&self, value: usize) -> bool { self.code.kinds.get(value) == Some(&Kind::Ref) }
    fn local_type(&self, value: usize) -> Option<ValType> {
        let kind = self.code.kinds.get(value)?;
        let (b, at) = self.places[value];
        if matches!(self.code.blocks[b].code[at].inst, Inst::Param(..)) { None } else { Some(local_type(*kind)) }
    }
    fn can_collect(&self, instr: usize) -> bool { let m = self.machine(instr); m.has_debug_info() }
    fn calls_method(&self, instr: usize) -> bool { matches!(self.machine(instr).inst, Inst::Call(Callee::Java(_))) }
    fn is_set_by_call(&self, instr: usize) -> bool { matches!(self.machine(instr).inst, Inst::CallResult(_)) }
}

/// An address outside of the heap has 64 bits here, as in the graph.
fn local_type(kind: Kind) -> ValType {
    match kind {
        Kind::Int | Kind::Ref => ValType::I32,
        Kind::Long | Kind::Raw => ValType::I64,
        Kind::Float => ValType::F32,
        Kind::Double => ValType::F64,
        Kind::Vector(..) => ValType::V128,
    }
}

/// A branch is hardly ever taken if it is so much rarer than the other one.
const RARE: f64 = 0.01;

/// A place that calls something.
pub(super) struct Site<'a> {
    m: &'a Machine,
    /// The references that are needed behind it, if a collection can happen.
    live: Vec<usize>,
    /// The method is left there.
    leaves: bool,
}

struct C2Generator<'a> {
    c: Code<'a>,
    n: Numbered<'a>,
    live: Liveness,
    method: &'a MethodInfo,
    /// By index in `Liveness::locals`.
    locals: Vec<Local>,
    /// The first of the slots for `CallPlace::values`.
    first_value: usize,
    /// The references whose local is right.
    valid: BitSet,
    /// Between the two barriers of a volatile access. Loads that the scheduler put there too aren't slower for it.
    is_volatile: bool,
}

pub(super) fn generate(method: &MethodInfo, osr_bci: Option<usize>, code: &MachineCode, env: &Environment) -> Result<CompiledCode, Bailout> {
    if code.blocks.len() > MAX_BLOCKS { return Err("too many blocks"); }
    let n = Numbered::new(code);
    let preds: Vec<_> = (0..code.blocks.len()).map(|b| liveness::Method::preds(&n, b)).collect();
    let blocks = Blocks::new(&n.order, &preds, dominated(&n.order, &preds), |_| false)?;
    let live = Liveness::compute(&n);
    let mut c = Code::new(Signature::of_code(method, osr_bci), env)?;
    let locals = live.locals.iter().map(|&ty| c.f.new_local(ty)).collect();
    let original_pc = live.slots;
    c.slots = original_pc + 1;
    let without_card = new_objects::stores_without_card(code);
    let valid = BitSet::new(n.places.len());
    let mut g = C2Generator { c, n, live, method, locals, first_value: original_pc + 1, valid, is_volatile: false };
    let mut blocks = blocks;
    while let Some(b) = blocks.next(&mut g.c.f) { g.block(b, &without_card[b], &mut blocks); }
    let Finished { code, begin, debug_info, frame_size } = g.c.finish(method, osr_bci.is_some())?;
    Ok(CompiledCode { code, begin, debug_info, frame_size, unwind: UNWIND, deoptimization: DEOPTIMIZATION, original_pc: 8 * original_pc, dependencies: vec![], objects: vec![] })
}

/// By block: those that it dominates immediately. Without the ways that WebAssembly doesn't have, others
/// than in `Block::idom`.
fn dominated(order: &[usize], preds: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut idom = vec![usize::MAX; preds.len()];
    idom[order[0]] = order[0];
    let mut changed = true;
    while std::mem::take(&mut changed) {
        for &b in &order[1..] {
            let mut known = preds[b].iter().copied().filter(|&p| idom[p] != usize::MAX);
            let first = known.next().expect("a predecessor comes earlier");
            // The numbers are those of reverse post-order.
            let common = known.fold(first, |mut x, mut y| { while x != y { if x > y { x = idom[x]; } else { y = idom[y]; } } x });
            changed |= std::mem::replace(&mut idom[b], common) != common;
        }
    }
    let mut children = vec![vec![]; preds.len()];
    for &b in &order[1..] { children[idom[b]].push(b); }
    children
}

impl<'a> Generator<'a> for C2Generator<'a> {
    type Value = V;
    type Site = Site<'a>;

    fn code(&mut self) -> &mut Code<'a> { &mut self.c }
    fn is_predicate(_: &Site) -> bool { false }
    fn ty(&self, v: V) -> BasicType { self.kind(v).basic_type() }
    fn get(&mut self, v: V) {
        if !self.n.is_constant[v.idx()] { let local = self.local(v); return self.c.f.get(local); }
        match self.n.machine(v.idx()).inst {
            Inst::Con(ty) => self.constant(ty, self.kind(v)),
            _ => { self.c.f.get(THREAD); self.c.f.op(Op::I64ExtendI32U); }
        }
    }

    fn add_call(&mut self, site: &Site) -> CallPlace<V> {
        let m = site.m;
        let mut references: Vec<_> = site.live.iter().map(|&v| V(v as u32)).collect();
        let mut values: Vec<(V, usize)> = vec![];
        let mut place = |v: V| {
            if self.n.code.kinds[v.idx()] == Kind::Ref {
                references.push(v);
                return self.live.slot[v.idx()].expect("a reference in a state");
            }
            values.iter().find(|known| known.0 == v).map(|known| known.1).unwrap_or_else(|| {
                values.push((v, self.first_value + values.len()));
                self.first_value + values.len() - 1
            })
        };
        let of_use = |place: &mut dyn FnMut(V) -> usize, u: usize| 8 * place(m.uses[u].value().expect("a value")) as i32;
        let mut source = |value: StateValue| match value {
            StateValue::Constant(bits) => ValueSource::Constant(bits),
            StateValue::Use(u) => ValueSource::Frame(of_use(&mut place, u)),
            StateValue::Object(i) => ValueSource::Object(i),
        };
        // The innermost one is first there.
        let is_left = m.handlers.is_empty() && m.state.last().is_some_and(|s| s.resume == Resume::Throw);
        let states = m.state.iter().rev().filter(|_| !is_left).map(|s| FrameState {
            locals: s.locals.iter().map(|v| v.map(|(ty, value)| (ty, source(value)))).collect(),
            stack: s.stack.iter().map(|&(ty, value)| (ty, source(value))).collect(),
            resume: s.resume,
            locked: s.locked.clone(),
        }).collect();
        let objects = m.objects.iter().map(|o| ObjectValue { class: o.class, length: o.length, fields: o.fields.iter().map(|&(i, ty, value)| (i, ty, source(value))).collect(), cache: o.cache }).collect();
        let locks: Box<[_]> = if m.state.is_empty() { Box::new([None]) } else { m.state.iter().rev().map(|s| s.lock.map(|u| of_use(&mut place, u))).collect() };
        references.sort();
        references.dedup();
        let pc_offset = FIRST_CALL + self.c.debug_info.len();
        self.c.slots = self.c.slots.max(self.first_value + values.len());
        self.c.debug_info.push(DebugInfo {
            pc_offset,
            // A check that is no bytecode of its own can be anywhere in the method.
            positions: if m.state.is_empty() { Box::new([(self.method as *const _, 0)]) } else { m.state.iter().rev().map(|s| (s.method, s.bci)).collect() },
            oops: references.iter().map(|v| 8 * self.live.slot[v.idx()].expect("a reference that is alive during a call") as i32).collect(),
            locks,
            // The interpreter runs them.
            handlers: m.handlers.iter().map(|&place| (place, DEOPTIMIZATION)).collect(),
            states,
            objects,
        });
        CallPlace { return_address: self.c.begin + pc_offset, values, references }
    }
    fn store_values(&mut self, call: &CallPlace<V>) {
        for &(v, slot) in &call.values {
            self.c.get_frame();
            self.get(v);
            let ty = self.ty(v);
            to_bits(&mut self.c.f, ty);
            self.c.f.access(Access::I64Store, slot_offset(slot));
        }
    }
    fn store_references(&mut self, call: &CallPlace<V>) {
        for &v in &call.references { if !self.live.is_stored.contains(v.idx()) { self.store_slot(v); } }
    }
    fn load_references(&mut self, site: &Site) {
        for &v in &site.live { if self.valid.contains(v) { self.load_slot(V(v as u32)); } }
    }
}

impl<'a> C2Generator<'a> {
    // Values.

    fn kind(&self, v: V) -> Kind { self.n.code.kinds[v.idx()] }
    fn local(&self, v: V) -> Local {
        match self.n.machine(v.idx()).inst {
            Inst::Param(ArgLocation(i), _) => FIRST_ARGUMENT + i as u32,
            _ => self.locals[self.live.local[v.idx()].expect("a value that is used")],
        }
    }
    fn constant(&mut self, ty: Type, kind: Kind) {
        if let Some(address) = ty.as_object() {
            // The collector updates it.
            self.c.f.address(address);
            return self.c.f.access(Access::I32Load, 0);
        }
        let bits = ty.constant_bits().expect("a constant");
        match local_type(kind) {
            ValType::I32 => self.c.f.i32(bits as i32),
            ValType::I64 => self.c.f.i64(bits as i64),
            ValType::F32 => self.c.f.f32(f32::from_bits(bits as u32)),
            ValType::F64 => self.c.f.f64(f64::from_bits(bits)),
            ValType::V128 => unreachable!("a vector as a constant"),
        }
    }
    /// With 32 bits, or 64.
    fn get_as(&mut self, v: V, wanted: ValType) {
        self.get(v);
        let ty = local_type(self.kind(v));
        convert(&mut self.c.f, ty, wanted);
    }
    /// Make the local of a reference right.
    fn ensure(&mut self, v: V) {
        if self.kind(v) != Kind::Ref || self.n.is_constant[v.idx()] || self.valid.contains(v.idx()) { return; }
        self.load_slot(v);
        self.valid.insert(v.idx());
    }
    /// The value is on the stack.
    fn set(&mut self, v: V) {
        let local = self.local(v);
        self.c.f.set(local);
        self.has_value(v);
    }
    /// Its local has just got it.
    fn has_value(&mut self, v: V) {
        self.valid.insert(v.idx());
        if self.live.is_stored.contains(v.idx()) { self.store_slot(v); }
    }
    fn store_slot(&mut self, v: V) {
        self.c.get_frame();
        self.get(v);
        self.c.f.op(Op::I64ExtendI32U);
        self.c.f.access(Access::I64Store, slot_offset(self.live.slot[v.idx()].expect("a reference that is alive during a call")));
    }
    fn load_slot(&mut self, v: V) {
        self.c.get_frame();
        self.c.f.access(Access::I32Load, slot_offset(self.live.slot[v.idx()].expect("a reference that is alive during a call")));
        let local = self.local(v);
        self.c.f.set(local);
    }

    // Control flow.

    fn block(&mut self, b: usize, without_card: &[usize], blocks: &mut Blocks) {
        let code = &self.n.code.blocks[b];
        self.valid = self.live.valid[b].clone();
        let (end, nodes) = code.code.split_last().expect("the end of a block");
        for m in nodes.iter().filter(|m| m.inst == Inst::Phi) { self.has_value(m.def.and_then(|d| d.value()).expect("a value")); }
        let mut result_is_set = false;
        for (at, m) in nodes.iter().enumerate() {
            let number = self.n.numbers[b][at];
            if m.inst == Inst::Phi || self.n.is_constant[number] { continue; }
            for v in m.uses[..m.operands].iter().filter_map(|u| u.value()) { self.ensure(v); }
            // The last call before such an end is what doesn't return.
            let leaves = matches!(end.inst, Inst::Catch { returns: false }) && !nodes[at + 1..].iter().any(|n| matches!(n.inst, Inst::Call(_)));
            let site = Site { m, leaves, live: self.live.after.get(&Call::Instr(number)).cloned().unwrap_or_default() };
            match m.inst {
                Inst::Call(callee) => {
                    // What it gives is the value of the next node.
                    let result = nodes.get(at + 1).filter(|next| matches!(next.inst, Inst::CallResult(_))).and_then(|next| next.def?.value());
                    self.call(callee, result, &site);
                    result_is_set = result.is_some();
                }
                Inst::CallResult(_) => debug_assert!(std::mem::take(&mut result_is_set), "a result without a call"),
                _ => self.node(m, !without_card.contains(&at), &site),
            }
        }
        for v in end.uses[..end.operands].iter().filter_map(|u| u.value()) { self.ensure(v); }
        match end.inst {
            Inst::Jump => {
                self.move_to_phis(b);
                blocks.goto(code.succs[0]);
            }
            Inst::Branch(c, test) => {
                self.compare(c, test, &end.uses);
                let [then, otherwise] = [0, 1].map(|i| self.n.code.blocks[code.succs[i]].frequency);
                let is_likely = if then < otherwise * RARE { Some(false) } else if otherwise < then * RARE { Some(true) } else { None };
                blocks.branch(&mut self.c.f, code.succs[0], code.succs[1], is_likely);
            }
            Inst::Return => {
                if let Some(v) = end.uses.first().and_then(|u| u.value()) { self.get(v); }
                self.c.f.op(Op::Return);
            }
            Inst::Trap(reason) => self.leave(VmCall::UncommonTrap, [Argument::Number(reason as usize), Argument::Number(0)], &Site { m: end, live: vec![], leaves: true }),
            // The call before has left the method.
            Inst::Catch { returns: false } => self.c.f.op(Op::Unreachable),
            inst => unreachable!("{inst:?} at the end of a block"),
        }
    }

    fn move_to_phis(&mut self, from: usize) {
        let moves = self.n.phi_operands(from);
        for &(_, v) in &moves { self.ensure(v); }
        let moves: Vec<_> = moves.into_iter().filter(|&(phi, v)| self.n.is_constant[v.idx()] || self.local(v) != self.local(phi)).collect();
        for &(phi, v) in &moves { self.get_as(v, local_type(self.kind(phi))); }
        for &(phi, _) in moves.iter().rev() {
            let local = self.local(phi);
            self.c.f.set(local);
        }
    }

    /// Whether it holds, on the stack. If one of two floating-point values is not a number, the first is less.
    fn compare(&mut self, c: Comparison, test: Test, uses: &[Operand]) {
        let x = uses[0].value().expect("a value");
        let ty = local_type(self.kind(x));
        self.get(x);
        let is_zero = matches!((c.of, c.with), (Compared::Signed { .. } | Compared::Unsigned { .. }, With::Immediate(0)));
        if is_zero && matches!(test, Test::Eq | Test::Ne) {
            self.c.f.op(if ty == ValType::I64 { Op::I64Eqz } else { Op::I32Eqz });
            if test == Test::Ne { self.c.f.op(Op::I32Eqz); }
            return;
        }
        match c.with {
            With::Register => self.get_as(uses[1].value().expect("a value"), ty),
            With::Immediate(imm) => if ty == ValType::I64 { self.c.f.i64(imm as i64) } else { self.c.f.i32(imm) },
            With::Constant(bits) => if ty == ValType::F64 { self.c.f.f64(f64::from_bits(bits)) } else { self.c.f.f32(f32::from_bits(bits as u32)) },
        }
        if let Compared::Bits { .. } = c.of {
            self.c.f.op(if ty == ValType::I64 { Op::I64And } else { Op::I32And });
            if let Test::Eq | Test::Ne = test {
                self.c.f.op(if ty == ValType::I64 { Op::I64Eqz } else { Op::I32Eqz });
                if test == Test::Ne { self.c.f.op(Op::I32Eqz); }
                return;
            }
            if ty == ValType::I64 { self.c.f.i64(0) } else { self.c.f.i32(0) }
        }
        self.c.f.ops(comparison(test, ty, matches!(c.of, Compared::Unsigned { .. })));
    }

    fn node(&mut self, m: &'a Machine, needs_card: bool, site: &Site<'a>) {
        let using = |i: usize| m.uses[i].value().expect("a value");
        let def = m.def.and_then(|d| d.value());
        let ty = def.map_or(ValType::I32, |v| local_type(self.kind(v)));
        let is_long = ty == ValType::I64;
        let [temp, temp1, _] = self.c.temps;
        match m.inst {
            Inst::Param(..) => return self.has_value(def.expect("a value")),
            Inst::Con(constant) => self.constant(constant, self.kind(def.expect("a value"))),
            Inst::Copy(_) => self.get_as(using(0), ty),
            Inst::Add { .. } => self.binary(using(0), using(1), ty, Alu::Add),
            Inst::AddImm { imm, .. } => { self.get_as(using(0), ty); self.immediate(imm, ty); self.alu(Alu::Add, ty); }
            Inst::Lea { scale, disp, .. } => {
                self.get_as(using(0), ty);
                self.get_as(using(1), ty);
                if scale > 0 { self.immediate(scale as i32, ty); self.c.f.op(if is_long { Op::I64Shl } else { Op::I32Shl }); }
                self.alu(Alu::Add, ty);
                if disp != 0 { self.immediate(disp, ty); self.alu(Alu::Add, ty); }
            }
            Inst::Alu { op, .. } => self.binary(using(0), using(1), ty, op),
            Inst::AluImm { op, imm, .. } => { self.get_as(using(0), ty); self.immediate(imm, ty); self.alu(op, ty); }
            Inst::Mul { .. } => { self.get_as(using(0), ty); self.get_as(using(1), ty); self.c.f.op(if is_long { Op::I64Mul } else { Op::I32Mul }); }
            Inst::MulImm { imm, .. } => { self.get_as(using(0), ty); self.immediate(imm, ty); self.c.f.op(if is_long { Op::I64Mul } else { Op::I32Mul }); }
            Inst::MulHigh => {
                self.get(using(0));
                self.get(using(1));
                self.c.call_rust(stubs::multiply_high as usize, &[ValType::I64; 2], Some(ValType::I64));
            }
            Inst::Shift { kind, .. } => {
                self.get_as(using(0), ty);
                self.get_as(using(1), ty);
                self.c.f.op(shift(kind, is_long));
            }
            Inst::ShiftImm { kind, count, .. } => { self.get_as(using(0), ty); self.immediate(count as i32, ty); self.c.f.op(shift(kind, is_long)); }
            Inst::Neg { .. } => { self.immediate(0, ty); self.get_as(using(0), ty); self.alu(Alu::Sub, ty); }
            Inst::Divide { can_overflow, .. } => {
                let (x, y) = (using(0), using(1));
                if can_overflow {
                    // The least number divided by -1 doesn't fit.
                    self.get(y);
                    self.immediate(-1, ty);
                    self.c.f.op(if is_long { Op::I64Eq } else { Op::I32Eq });
                    self.c.f.if_with(ty);
                    self.immediate(0, ty);
                    self.get(x);
                    self.alu(Alu::Sub, ty);
                    self.c.f.op(Op::Else);
                }
                self.get(x);
                self.get(y);
                self.c.f.op(if is_long { Op::I64DivS } else { Op::I32DivS });
                if can_overflow { self.c.f.op(Op::End); }
            }
            Inst::Remainder { .. } => { self.get(using(0)); self.get(using(1)); self.c.f.op(if is_long { Op::I64RemS } else { Op::I32RemS }); }
            Inst::Extend(extension) => {
                let x = using(0);
                match extension {
                    Extension::Signed32 => { self.get_as(x, ValType::I32); self.c.f.op(Op::I64ExtendI32S); }
                    Extension::Signed8 | Extension::Signed16 => {
                        self.get_as(x, ValType::I32);
                        self.c.f.op(if extension == Extension::Signed8 { Op::I32Extend8S } else { Op::I32Extend16S });
                        if is_long { self.c.f.op(Op::I64ExtendI32S); }
                    }
                    Extension::Zero32 => { self.get_as(x, ValType::I32); convert(&mut self.c.f, ValType::I32, ty); }
                    Extension::Zero8 | Extension::Zero16 => { self.get_as(x, ty); self.immediate(if extension == Extension::Zero8 { 0xff } else { 0xffff }, ty); self.alu(Alu::And, ty); }
                }
            }
            Inst::Float { op, .. } => { self.get(using(0)); self.get(using(1)); self.c.f.op(float(op, ty)); }
            Inst::FloatCon { op, bits, double } => {
                self.get(using(0));
                if double { self.c.f.f64(f64::from_bits(bits)) } else { self.c.f.f32(f32::from_bits(bits as u32)) }
                self.c.f.op(float(op, ty));
            }
            Inst::FloatNeg { double } => { self.get(using(0)); self.c.f.op(if double { Op::F64Neg } else { Op::F32Neg }); }
            Inst::FloatAbs { double } => { self.get(using(0)); self.c.f.op(if double { Op::F64Abs } else { Op::F32Abs }); }
            Inst::Abs { .. } => {
                let x = using(0);
                self.immediate(0, ty);
                self.get(x);
                self.alu(Alu::Sub, ty);
                self.get(x);
                self.get(x);
                self.immediate(0, ty);
                self.c.f.ops(&[if is_long { Op::I64LtS } else { Op::I32LtS }, Op::Select]);
            }
            Inst::MinMax { is_max, .. } => {
                for v in [using(0), using(1), using(0), using(1)] { self.get(v); }
                self.c.f.ops(&[match (is_max, is_long) { (true, true) => Op::I64GtS, (true, false) => Op::I32GtS, (false, true) => Op::I64LtS, _ => Op::I32LtS }, Op::Select]);
            }
            Inst::CountBits { w, op } => {
                self.get(using(0));
                self.c.f.op(match (op, w) {
                    (CountBits::LeadingZeros, false) => Op::I32Clz,
                    (CountBits::TrailingZeros, false) => Op::I32Ctz,
                    (CountBits::Ones, false) => Op::I32Popcnt,
                    (CountBits::LeadingZeros, true) => Op::I64Clz,
                    (CountBits::TrailingZeros, true) => Op::I64Ctz,
                    (CountBits::Ones, true) => Op::I64Popcnt,
                });
                if w { self.c.f.op(Op::I32WrapI64); }
            }
            Inst::ReverseBytes { w: false } => { self.get(using(0)); self.c.f.set(temp); self.reverse_bytes(temp); }
            Inst::ReverseBytes { w: true } => {
                self.get(using(0));
                self.c.f.op(Op::I32WrapI64);
                self.c.f.set(temp);
                self.reverse_bytes(temp);
                self.c.f.op(Op::I64ExtendI32U);
                self.c.f.i64(32);
                self.c.f.op(Op::I64Shl);
                self.get(using(0));
                self.c.f.i64(32);
                self.c.f.ops(&[Op::I64ShrU, Op::I32WrapI64]);
                self.c.f.set(temp);
                self.reverse_bytes(temp);
                self.c.f.ops(&[Op::I64ExtendI32U, Op::I64Or]);
            }
            Inst::Sqrt => { self.get(using(0)); self.c.f.op(Op::F64Sqrt); }
            Inst::Round(mode) => { self.get(using(0)); self.c.f.op(match mode { Rounding::Nearest => Op::F64Nearest, Rounding::Floor => Op::F64Floor, Rounding::Ceil => Op::F64Ceil }); }
            Inst::Math(function) => {
                let params: Vec<_> = m.uses[..m.operands].iter().map(|u| local_type(self.kind(u.value().expect("a value")))).collect();
                for i in 0..m.operands { self.get(using(i)); }
                self.c.call_rust(function, &params, Some(ty));
            }
            Inst::Move { from } => {
                self.get(using(0));
                self.c.f.op(match from { Kind::Float => Op::I32ReinterpretF32, Kind::Double => Op::I64ReinterpretF64, Kind::Int => Op::F32ReinterpretI32, _ => Op::F64ReinterpretI64 });
            }
            Inst::IntToFloat { w, double } => {
                self.get(using(0));
                self.c.f.op(match (w, double) { (false, false) => Op::F32ConvertI32S, (false, true) => Op::F64ConvertI32S, (true, false) => Op::F32ConvertI64S, (true, true) => Op::F64ConvertI64S });
            }
            Inst::FloatToInt { w, double } => {
                self.get(using(0));
                self.c.float_to_int(match (w, double) { (false, false) => Truncate::I32F32, (false, true) => Truncate::I32F64, (true, false) => Truncate::I64F32, (true, true) => Truncate::I64F64 });
            }
            Inst::FloatToFloat { double } => { self.get(using(0)); self.c.f.op(if double { Op::F32DemoteF64 } else { Op::F64PromoteF32 }); }
            Inst::Order(c) => {
                // (x > y) - (x < y), where a value that is no number makes the first less.
                self.compare(c, Test::Gt, &m.uses);
                self.compare(c, Test::Lt, &m.uses);
                self.c.f.op(Op::I32Sub);
            }
            Inst::Set(c, test) => self.compare(c, test, &m.uses),
            Inst::Choose(_, c, test) => {
                self.get_as(using(1), ty);
                self.get_as(using(0), ty);
                self.compare(c, test, &m.uses[2..]);
                self.c.f.op(Op::Select);
            }
            Inst::SafePoint => {
                // Without fast allocations each poll collects too.
                if self.c.env.fast_allocation {
                    let word = self.c.env.poll_word();
                    self.c.f.address(word);
                    self.c.f.access(Access::I32Load, 0);
                } else {
                    self.c.f.i32(1);
                }
                self.c.f.if_rarely();
                self.call_vm(VmCall::Safepoint, [Argument::Number(0); 2], site);
                return self.c.f.op(Op::End);
            }
            Inst::Load(cell, at) => {
                let offset = self.address(at, &m.uses);
                self.load(cell, offset, ty);
            }
            Inst::Store(cell, at, imm) => return self.store(cell, at, imm, &m.uses[..m.operands], needs_card),
            Inst::IsInstance(class) => {
                match class {
                    Some(class) => self.c.f.address(class as usize),
                    None => self.get_as(using(1), ValType::I32),
                }
                self.c.f.set(temp1);
                let argument = class.map_or_else(|| Argument::Value(using(1)), |class| Argument::Number(class as usize));
                let result = def.expect("a value");
                let local = self.local(result);
                self.is_instance(local, temp1, using(0), class, argument, site);
                return self.has_value(result);
            }
            Inst::MemBar(bar) => {
                self.is_volatile = bar == Bar::Before;
                if let Bar::Fence { .. } = bar { self.c.f.fence(); }
                return;
            }
            Inst::Vector(op, kind) => self.vector(op, kind, m),
            Inst::ConvertVector { from, to, signed } => {
                self.get(using(0));
                let (Kind::Vector(from, _), Kind::Vector(to, _)) = (from, to) else { unreachable!("not of vectors") };
                match (from, to) {
                    (Lane::Byte, Lane::Int) => {
                        self.c.f.simd(if signed { Simd::I16x8ExtendLowI8x16S } else { Simd::I16x8ExtendLowI8x16U });
                        self.c.f.simd(if signed { Simd::I32x4ExtendLowI16x8S } else { Simd::I32x4ExtendLowI16x8U });
                    }
                    (Lane::Short, Lane::Int) => self.c.f.simd(if signed { Simd::I32x4ExtendLowI16x8S } else { Simd::I32x4ExtendLowI16x8U }),
                    (Lane::Int, Lane::Long) => self.c.f.simd(if signed { Simd::I64x2ExtendLowI32x4S } else { Simd::I64x2ExtendLowI32x4U }),
                    (Lane::Int, Lane::Double) => self.c.f.simd(Simd::F64x2ConvertLowI32x4S),
                    (Lane::Int, Lane::Float) => self.c.f.simd(Simd::F32x4ConvertI32x4S),
                    (Lane::Float, Lane::Double) => self.c.f.simd(Simd::F64x2PromoteLowF32x4),
                    _ => unreachable!("{from:?} to {to:?}"),
                }
            }
            inst => unreachable!("{inst:?} isn't for WebAssembly"),
        }
        self.set(def.expect("a value"));
    }

    fn immediate(&mut self, imm: i32, ty: ValType) { if ty == ValType::I64 { self.c.f.i64(imm as i64) } else { self.c.f.i32(imm) } }
    fn binary(&mut self, x: V, y: V, ty: ValType, op: Alu) {
        self.get_as(x, ty);
        self.get_as(y, ty);
        self.alu(op, ty);
    }
    fn alu(&mut self, op: Alu, ty: ValType) {
        self.c.f.op(match (op, ty == ValType::I64) {
            (Alu::Add, false) => Op::I32Add,
            (Alu::Sub, false) => Op::I32Sub,
            (Alu::And, false) => Op::I32And,
            (Alu::Or, false) => Op::I32Or,
            (Alu::Xor, false) => Op::I32Xor,
            (Alu::Add, true) => Op::I64Add,
            (Alu::Sub, true) => Op::I64Sub,
            (Alu::And, true) => Op::I64And,
            (Alu::Or, true) => Op::I64Or,
            (Alu::Xor, true) => Op::I64Xor,
            (op, _) => unreachable!("{op:?} as arithmetic"),
        });
    }
    /// Of the int in a local, on the stack.
    fn reverse_bytes(&mut self, x: Local) {
        for (count, mask, then) in [(8, 0x00ff_00ff, None), (24, 0xff00_ff00_u32 as i32, Some(Op::I32Or))] {
            self.c.f.get(x);
            self.c.f.i32(count);
            self.c.f.op(Op::I32Rotl);
            self.c.f.i32(mask);
            self.c.f.op(Op::I32And);
            if let Some(op) = then { self.c.f.op(op); }
        }
    }

    // Memory.

    /// Leaves an address on the stack, and gives the offset from there.
    fn address(&mut self, at: Address, uses: &[Operand]) -> u32 {
        let mut uses = uses.iter().map(|u| u.value().expect("a value"));
        // With an object before it, all that is added stays in the memory.
        let offset = if at.base { u32::try_from(at.disp).ok().filter(|&o| o <= i32::MAX as u32) } else { None };
        if at.base { self.get_as(uses.next().expect("a base"), ValType::I32); }
        if at.index {
            self.get_as(uses.next().expect("an index"), ValType::I32);
            if at.scale > 0 { self.c.f.i32(at.scale as i32); self.c.f.op(Op::I32Shl); }
            if at.base { self.c.f.op(Op::I32Add); }
        }
        if let Some(offset) = offset { return offset; }
        if at.disp != 0 || !at.base && !at.index {
            self.c.f.i32(at.disp as i32);
            if at.base || at.index { self.c.f.op(Op::I32Add); }
        }
        0
    }
    fn load(&mut self, cell: Cell, offset: u32, ty: ValType) {
        if let Cell::Vector(..) = cell { return self.c.f.load_vector(1 << cell.log2_size(), offset); }
        let (access, loaded) = match cell {
            Cell::Bool | Cell::UByte => (Access::I32Load8U, ValType::I32),
            Cell::Byte => (Access::I32Load8S, ValType::I32),
            Cell::Char => (Access::I32Load16U, ValType::I32),
            Cell::Short => (Access::I32Load16S, ValType::I32),
            Cell::Int | Cell::Narrow | Cell::Wide | Cell::Raw => (Access::I32Load, ValType::I32),
            Cell::Long => (Access::I64Load, ValType::I64),
            Cell::Float => (Access::F32Load, ValType::F32),
            Cell::Double => (Access::F64Load, ValType::F64),
            Cell::Vector(..) => unreachable!("done above"),
        };
        if self.is_volatile { self.c.f.atomic_load(access, offset); } else { self.c.f.access(access, offset); }
        if cell == Cell::Narrow { self.c.decompress(); }
        convert(&mut self.c.f, loaded, ty);
    }
    fn store(&mut self, cell: Cell, at: Address, imm: Option<i32>, uses: &[Operand], needs_card: bool) {
        let offset = self.address(at, uses);
        let marks = cell == Cell::Narrow && imm.is_none() && needs_card;
        let to = self.c.temps[0];
        if marks { self.c.f.tee(to); }
        if let Cell::Vector(..) = cell {
            self.get(uses[at.operands()].value().expect("a value"));
            return self.c.f.store_vector(1 << cell.log2_size(), offset);
        }
        let (access, stored) = match cell {
            Cell::Bool | Cell::Byte | Cell::UByte => (Access::I32Store8, ValType::I32),
            Cell::Char | Cell::Short => (Access::I32Store16, ValType::I32),
            Cell::Int | Cell::Narrow => (Access::I32Store, ValType::I32),
            // All 8 bytes, as others read them.
            Cell::Long | Cell::Wide | Cell::Raw => (Access::I64Store, ValType::I64),
            Cell::Float => (Access::F32Store, ValType::F32),
            Cell::Double => (Access::F64Store, ValType::F64),
            Cell::Vector(..) => unreachable!("done above"),
        };
        match imm {
            Some(imm) => self.immediate(imm, stored),
            None => {
                self.get_as(uses[at.operands()].value().expect("a value"), stored);
                if cell == Cell::Narrow { self.c.compress(); }
            }
        }
        if self.is_volatile { self.c.f.atomic_store(access, offset); } else { self.c.f.access(access, offset); }
        if marks { self.c.f.get(to); self.c.mark_card(offset); }
    }

    // Calls.

    /// `result`: the value of the node behind it.
    fn call(&mut self, callee: Callee, result: Option<V>, site: &Site<'a>) {
        let m = site.m;
        let args: Vec<_> = m.uses[..m.operands].iter().map(|u| u.value().expect("a value")).collect();
        let none = [Argument::Number(0); 2];
        let temp = self.c.temps[0];
        match callee {
            Callee::Java(target) => {
                let Some(Resume::After { result: ty, .. }) = m.state.last().map(|s| s.resume) else { return self.c.failure = Some("a call that doesn't come back") };
                let local = result.map(|v| self.local(v)).or_else(|| Some(match val_type(ty)? { ValType::I32 => self.c.temps[2], ValType::I64 => self.c.long_temp, ty => self.c.f.new_local(ty) }));
                self.call_method(target, &args, ty, local, site);
                self.valid.clear();
                if let Some(v) = result { self.has_value(v); }
                return;
            }
            Callee::ArrayCopy(method) => {
                self.c.f.get(THREAD);
                for &a in &args {
                    self.get(a);
                    if self.kind(a) == Kind::Ref { self.c.f.op(Op::I64ExtendI32U); }
                }
                self.c.call_rust(generic_arraycopy as usize, &[ValType::I32, ValType::I64, ValType::I32, ValType::I64, ValType::I32, ValType::I32], Some(ValType::I32));
                self.c.f.op(Op::I32Eqz);
                self.c.f.if_rarely();
                self.call_method(CallTarget::Method(method), &args, BasicType::Void, None, site);
                self.load_references(site);
                return self.c.f.op(Op::End);
            }
            Callee::Vm(call) => {
                let mut arguments = none;
                if args.len() <= arguments.len() { for (a, &v) in arguments.iter_mut().zip(&args) { *a = Argument::Value(v); } }
                if site.leaves { return self.leave(call, arguments, site); }
                if args.len() <= arguments.len() { self.call_vm(call, arguments, site); } else { self.call_vm_with_more(call, &args.iter().map(|&v| Argument::Value(v)).collect::<Vec<_>>(), site); }
                let Some(ty) = result.map(|v| self.ty(v)) else { return };
                self.c.get_result();
                from_bits(&mut self.c.f, ty);
            }
            Callee::NewInstance(class) => self.new_instance(class, site),
            Callee::NewArray { class, is_zeroed } => self.new_array(class, args[0], is_zeroed, site),
            Callee::MonitorEnter | Callee::MonitorExit => {
                let locks = callee == Callee::MonitorEnter;
                let call = if locks { VmCall::MonitorEnter } else { VmCall::MonitorExit };
                self.c.f.get(THREAD);
                self.get(args[0]);
                self.c.lock_or_unlock(locks);
                self.c.f.op(Op::I32Eqz);
                self.c.f.if_rarely();
                self.call_vm(call, [Argument::Value(args[0]), Argument::Number(0)], site);
                return self.c.f.op(Op::End);
            }
            Callee::StoreCheck => return self.store_check(args[0], args[1], site),
            Callee::CopyElements(cell) => return self.copy_elements(cell, &args),
            // They only give longs.
            Callee::Leaf(function) => {
                self.c.call_rust(function, &[], Some(ValType::I64));
                if result.is_none() { return self.c.f.op(Op::Drop); }
            }
            Callee::CompareAndSet(cell) => self.compare_and_set(cell, &args),
            Callee::GetAndUpdate(cell, update) => {
                let is_wide = cell == Cell::Long;
                self.sum(&args[..2]);
                self.c.f.tee(temp);
                self.get(args[2]);
                if cell == Cell::Narrow { self.c.compress(); }
                self.c.f.atomic(match (update, is_wide) {
                    (Update::Add, true) => Atomic::I64Add,
                    (Update::Add, false) => Atomic::I32Add,
                    (Update::Set, true) => Atomic::I64Xchg,
                    (Update::Set, false) => Atomic::I32Xchg,
                }, 0);
                if cell == Cell::Narrow {
                    self.c.decompress();
                    self.c.f.get(temp);
                    self.c.mark_card(0);
                }
                if result.is_none() { return self.c.f.op(Op::Drop); }
            }
            Callee::Sort { function, offset, .. } => return self.sort(function, offset, &args),
            Callee::ArraysEqual { .. } | Callee::ArrayHash(_) => unreachable!("{callee:?} isn't for WebAssembly"),
        }
        match result { Some(v) => self.set(v), None => if !matches!(callee, Callee::Leaf(_) | Callee::GetAndUpdate(..)) { self.c.f.op(Op::Drop) } }
    }
    /// OptoRuntime::array_sort_Type and array_partition_Type
    fn sort(&mut self, function: usize, offset: i32, args: &[V]) {
        for (i, &v) in args.iter().enumerate() {
            self.get_as(v, ValType::I32);
            // The array, and that of the result.
            let start = match i { 0 => offset, 3 => ElemType::Int.base_offset() as i32, _ => continue };
            self.c.f.i32(start);
            self.c.f.op(Op::I32Add);
        }
        self.c.call_rust(function, &[ValType::I32; 6][..args.len()], None);
    }
    /// The address of an object and an offset.
    fn sum(&mut self, parts: &[V]) {
        self.get_as(parts[0], ValType::I32);
        self.get_as(parts[1], ValType::I32);
        self.c.f.op(Op::I32Add);
    }
    fn compare_and_set(&mut self, cell: Cell, args: &[V]) {
        let temp = self.c.temps[0];
        let is_long = cell == Cell::Long;
        self.sum(&args[..2]);
        self.c.f.tee(temp);
        for &x in &args[2..4] { self.get(x); if cell == Cell::Narrow { self.c.compress(); } }
        self.c.f.atomic(if is_long { Atomic::I64Cmpxchg } else { Atomic::I32Cmpxchg }, 0);
        self.get(args[2]);
        if cell == Cell::Narrow { self.c.compress(); }
        self.c.f.op(if is_long { Op::I64Eq } else { Op::I32Eq });
        if cell == Cell::Narrow { self.c.f.get(temp); self.c.mark_card(0); }
    }
    fn vector(&mut self, op: VectorOp, kind: Kind, m: &Machine) {
        let Kind::Vector(lane, _) = kind else { unreachable!("{kind:?} isn't of vectors") };
        let using = |i: usize| m.uses[i].value().expect("a value");
        let is_float = lane.kind().is_float();
        // Of bytes, shorts, ints, longs.
        let by_lane = |of: [Option<Simd>; 4]| of[lane.log2_size() as usize].expect("an instruction for these elements");
        let float = |single, double| if lane == Lane::Float { single } else { double };
        if op == VectorOp::Blend {
            for i in [2, 1, 0] { self.get(using(i)); }
            return self.c.f.simd(Simd::Bitselect);
        }
        for i in 0..m.operands { self.get(using(i)); }
        let simd = match op {
            VectorOp::First => return self.c.f.first_lane(local_type(lane.kind())),
            VectorOp::Replicate | VectorOp::Index(_) => {
                self.c.f.simd(match lane {
                    Lane::Byte => Simd::I8x16Splat, Lane::Short => Simd::I16x8Splat, Lane::Int => Simd::I32x4Splat,
                    Lane::Long => Simd::I64x2Splat, Lane::Float => Simd::F32x4Splat, Lane::Double => Simd::F64x2Splat,
                });
                let VectorOp::Index(by) = op else { return };
                self.c.f.v128(std::array::from_fn(|i| ((i / 4) as i32 * by as i32).to_le_bytes()[i % 4]));
                Simd::I32x4Add
            }
            VectorOp::Shl(by) | VectorOp::Shr(by) | VectorOp::Ushr(by) => {
                self.c.f.i32(by as i32);
                match op {
                    VectorOp::Shl(_) => by_lane([None, Some(Simd::I16x8Shl), Some(Simd::I32x4Shl), Some(Simd::I64x2Shl)]),
                    VectorOp::Shr(_) => by_lane([None, Some(Simd::I16x8ShrS), Some(Simd::I32x4ShrS), None]),
                    _ => by_lane([None, Some(Simd::I16x8ShrU), Some(Simd::I32x4ShrU), Some(Simd::I64x2ShrU)]),
                }
            }
            VectorOp::Shuffle(order) => {
                self.get(using(0));
                return self.c.f.shuffle(std::array::from_fn(|i| 4 * (order >> (2 * (i / 4)) & 3) + (i % 4) as u8));
            }
            VectorOp::Sqrt => float(Simd::F32x4Sqrt, Simd::F64x2Sqrt),
            VectorOp::Equal => by_lane([Some(Simd::I8x16Eq), Some(Simd::I16x8Eq), Some(Simd::I32x4Eq), Some(Simd::I64x2Eq)]),
            VectorOp::Greater => by_lane([Some(Simd::I8x16GtS), Some(Simd::I16x8GtS), Some(Simd::I32x4GtS), Some(Simd::I64x2GtS)]),
            VectorOp::Add if is_float => float(Simd::F32x4Add, Simd::F64x2Add),
            VectorOp::Sub if is_float => float(Simd::F32x4Sub, Simd::F64x2Sub),
            VectorOp::Mul if is_float => float(Simd::F32x4Mul, Simd::F64x2Mul),
            VectorOp::Div => float(Simd::F32x4Div, Simd::F64x2Div),
            VectorOp::Add => by_lane([Some(Simd::I8x16Add), Some(Simd::I16x8Add), Some(Simd::I32x4Add), Some(Simd::I64x2Add)]),
            VectorOp::Sub => by_lane([Some(Simd::I8x16Sub), Some(Simd::I16x8Sub), Some(Simd::I32x4Sub), Some(Simd::I64x2Sub)]),
            VectorOp::Mul => by_lane([None, Some(Simd::I16x8Mul), Some(Simd::I32x4Mul), Some(Simd::I64x2Mul)]),
            VectorOp::And => Simd::And,
            VectorOp::Or => Simd::Or,
            VectorOp::Xor => Simd::Xor,
            VectorOp::Min => Simd::I32x4MinS,
            VectorOp::Max => Simd::I32x4MaxS,
            VectorOp::Upper => unreachable!("a vector has 16 bytes"),
            VectorOp::Convert { .. } | VectorOp::Blend => unreachable!("another instruction"),
        };
        self.c.f.simd(simd);
    }

    /// Of a call of the arraycopy stubs: the addresses, and how much.
    fn copy_elements(&mut self, cell: Cell, args: &[V]) {
        let scale = cell.log2_size();
        let element = |g: &mut Self, array: V, index: V| {
            g.get_as(array, ValType::I32);
            g.get_as(index, ValType::I32);
            if scale > 0 { g.c.f.i32(scale as i32); g.c.f.op(Op::I32Shl); }
            g.c.f.op(Op::I32Add);
            g.c.f.i32(array_base_offset(scale as usize) as i32);
            g.c.f.op(Op::I32Add);
        };
        // The destination first, for both.
        element(self, args[2], args[3]);
        element(self, args[0], args[1]);
        self.get_as(args[4], ValType::I32);
        if cell == Cell::Narrow { return self.c.call_rust(copy_references as usize, &[ValType::I32; 3], None); }
        if scale > 0 { self.c.f.i32(scale as i32); self.c.f.op(Op::I32Shl); }
        self.c.f.copy_memory();
    }
}

fn convert(f: &mut Function, from: ValType, to: ValType) {
    match (from, to) {
        (ValType::I32, ValType::I64) => f.op(Op::I64ExtendI32U),
        (ValType::I64, ValType::I32) => f.op(Op::I32WrapI64),
        _ => debug_assert_eq!(from, to),
    }
}

fn shift(kind: ShiftKind, is_long: bool) -> Op {
    match (kind, is_long) {
        (ShiftKind::Shl, false) => Op::I32Shl,
        (ShiftKind::Sar, false) => Op::I32ShrS,
        (ShiftKind::Shr, false) => Op::I32ShrU,
        (ShiftKind::Shl, true) => Op::I64Shl,
        (ShiftKind::Sar, true) => Op::I64ShrS,
        (ShiftKind::Shr, true) => Op::I64ShrU,
    }
}

fn float(op: Sse, ty: ValType) -> Op {
    match (op, ty == ValType::F64) {
        (Sse::Add, false) => Op::F32Add,
        (Sse::Sub, false) => Op::F32Sub,
        (Sse::Mul, false) => Op::F32Mul,
        (Sse::Div, false) => Op::F32Div,
        (Sse::Add, true) => Op::F64Add,
        (Sse::Sub, true) => Op::F64Sub,
        (Sse::Mul, true) => Op::F64Mul,
        (Sse::Div, true) => Op::F64Div,
        (op, _) => unreachable!("{op:?} of two values"),
    }
}

/// Of two values on the stack.
fn comparison(test: Test, ty: ValType, is_unsigned: bool) -> &'static [Op] {
    match (ty, is_unsigned) {
        (ValType::I32, false) => match test { Test::Eq => &[Op::I32Eq], Test::Ne => &[Op::I32Ne], Test::Lt => &[Op::I32LtS], Test::Ge => &[Op::I32GeS], Test::Gt => &[Op::I32GtS], Test::Le => &[Op::I32LeS] },
        (ValType::I32, true) => match test { Test::Eq => &[Op::I32Eq], Test::Ne => &[Op::I32Ne], Test::Lt => &[Op::I32LtU], Test::Ge => &[Op::I32GeU], Test::Gt => &[Op::I32GtU], Test::Le => &[Op::I32LeU] },
        (ValType::I64, false) => match test { Test::Eq => &[Op::I64Eq], Test::Ne => &[Op::I64Ne], Test::Lt => &[Op::I64LtS], Test::Ge => &[Op::I64GeS], Test::Gt => &[Op::I64GtS], Test::Le => &[Op::I64LeS] },
        (ValType::I64, true) => match test { Test::Eq => &[Op::I64Eq], Test::Ne => &[Op::I64Ne], Test::Lt => &[Op::I64LtU], Test::Ge => &[Op::I64GeU], Test::Gt => &[Op::I64GtU], Test::Le => &[Op::I64LeU] },
        // Not a number is less.
        (ValType::F32, _) => match test { Test::Eq => &[Op::F32Eq], Test::Ne => &[Op::F32Ne], Test::Lt => &[Op::F32Ge, Op::I32Eqz], Test::Ge => &[Op::F32Ge], Test::Gt => &[Op::F32Gt], Test::Le => &[Op::F32Gt, Op::I32Eqz] },
        (ValType::F64, _) => match test { Test::Eq => &[Op::F64Eq], Test::Ne => &[Op::F64Ne], Test::Lt => &[Op::F64Ge, Op::I32Eqz], Test::Ge => &[Op::F64Ge], Test::Gt => &[Op::F64Gt], Test::Le => &[Op::F64Gt, Op::I32Eqz] },
        (ValType::V128, _) => unreachable!("a comparison of vectors"),
    }
}
