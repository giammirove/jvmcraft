//! From scheduled machine nodes to code (share/opto/output.cpp, block.cpp, and the encodings
//! of x86_64.ad).

use super::arrays;
use super::chaitin::Registers;
use super::graph::{Bar, Callee, Cell, Test, VectorOp};
use super::machine::*;
use super::new_objects;
use super::types::{Kind, Lane, Type};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::asm::x86_64::*;
use crate::compiler::ci::call_site::CallTarget;
use crate::compiler::ci::intrinsics::Update;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::code::nmethod::{CompiledCode, DebugInfo, FrameState, ObjectValue, Resume, ValueSource};
use crate::compiler::runtime::stubs::{ArgLocation, THREAD};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::runtime::call_linking::CallAssembler;
use crate::compiler::runtime::macro_assembler::{FPU_SCRATCH, KLASS_OFFSET, SCRATCH};
use crate::compiler::runtime::stubs::{saved_float_register_offset, saved_register_offset, RESULT};
use crate::compiler::runtime::vm_calls::{VmCall, ARGUMENTS};
use crate::compiler::runtime::Environment;
use crate::runtime::arraycopy::{copy_references, generic_arraycopy};
use crate::runtime::types::{array_base_offset, ElemType};
use crate::runtime::compressed_oops;
use std::ops::Range;

pub(super) const REGS: [Reg; 16] = {
    use Reg::*;
    [Rax, Rcx, Rdx, Rbx, Rsp, Rbp, Rsi, Rdi, R8, R9, R10, R11, R12, R13, R14, R15]
};

/// Code for rare cases, after the rest (C2CodeStub).
enum Stub<'a> {
    Safepoint { entry: Label, back: Label, node: &'a Machine },
    /// The operands of the node are the arguments, behind the class if there is one. The result
    /// goes to `result`.
    Vm { entry: Label, back: Label, call: VmCall, class: Option<*const ClassFile>, result: Option<Reg>, node: &'a Machine },
    Saturate { entry: Label, back: Label, double: bool, w: bool, src: Xmm, dst: Reg },
    /// The method itself, which finds out why nothing was copied.
    ArrayCopy { entry: Label, back: Label, method: *const MethodInfo, node: &'a Machine },
}

/// The exception handlers of a call: `Machine::handlers`, and the code of each.
type Handlers = Vec<((usize, usize), Label)>;

/// AllocateInstancePrefetchLines and AllocatePrefetchLines
const INSTANCE_PREFETCH_LINES: i32 = 1;
const ARRAY_PREFETCH_LINES: i32 = 3;

struct Output<'a> {
    a: Assembler,
    method: &'a MethodInfo,
    calls: CallAssembler,
    /// By `DebugInfo`: the blocks of its handlers, which get an address once they have one.
    handlers: Vec<Handlers>,
    env: &'a Environment,
    registers: &'a Registers,
    labels: Vec<Label>,
    /// Without the return address and the saved rbp.
    frame_size: i32,
    /// Bytes below the spilled values, for the arguments of calls.
    arguments: i32,
    stubs: Vec<Stub<'a>>,
    /// By index in `stubs`.
    stub_handlers: fxhash::FxHashMap<usize, Handlers>,
    debug_info: Vec<DebugInfo>,
    /// Whether the object of the store in progress can be in the old generation.
    needs_card: bool,
    /// Where the last access of an object is.
    access: Range<usize>,
    /// Those that can find null, and polls: where the code goes on then.
    faults: Vec<(Range<usize>, Label)>,
}

/// PhaseOutput::Output: once to know how far the jumps go, and then with short ones.
pub(super) fn output(method: &MethodInfo, is_osr: bool, code: &MachineCode, registers: &Registers, env: &Environment) -> CompiledCode {
    let (with_long_jumps, is_short) = fill_buffer(method, is_osr, code, registers, env, vec![]);
    if is_short.contains(&true) { fill_buffer(method, is_osr, code, registers, env, is_short).0 } else { with_long_jumps }
}
/// The code, and which of its jumps could be short.
fn fill_buffer<'a>(method: &'a MethodInfo, is_osr: bool, code: &'a MachineCode, registers: &'a Registers, env: &'a Environment, is_short: Vec<bool>) -> (CompiledCode, Vec<bool>) {
    let mut a = Assembler::with_avx(is_short);
    let calls = CallAssembler::new(&mut a, (!is_osr).then_some(method));
    let labels: Vec<_> = code.blocks.iter().map(|_| a.new_label()).collect();
    // A frame that calls the VM can be deoptimized.
    let nodes = || code.blocks.iter().flat_map(|b| &b.code);
    let has_calls = nodes().any(|m| m.has_debug_info());
    let words = nodes().map(|m| match m.inst {
        Inst::StoreArgument(n) => n + 1,
        Inst::Call(Callee::Vm(_) | Callee::ArrayCopy(_)) => m.operands,
        Inst::Call(Callee::Sort { .. }) => 1,
        _ => 0,
    }).max().unwrap_or(0).max(if has_calls { ARGUMENTS } else { 0 });
    let arguments = 8 * words as i32;
    let original_pc = arguments + 8 * code.slots.len() as i32;
    let frame_size = (original_pc + 8 * has_calls as i32 + 15) & !15;
    let mut o = Output { a, method, calls, handlers: vec![], env, registers, labels, frame_size, arguments, stubs: vec![], stub_handlers: Default::default(), debug_info: vec![], needs_card: true, access: 0..0, faults: vec![] };
    let stack_overflow = o.a.build_frame(frame_size, nodes().any(|m| matches!(m.inst, Inst::Call(Callee::Java(_) | Callee::ArrayCopy(_)))));

    let without_card = new_objects::stores_without_card(code);
    let order = lay_out(&code.blocks);
    // Block::set_loop_alignment, of the first block of each loop that is laid out.
    let mut is_loop_top = vec![false; code.blocks.len()];
    let mut has_top = vec![false; code.blocks.len()];
    for &b in &order { for header in code.loops_of(b) { if !std::mem::replace(&mut has_top[header], true) { is_loop_top[b] = true; } } }
    for (i, &b) in order.iter().enumerate() {
        if is_loop_top[b] { o.a.align(16); }
        o.a.bind(o.labels[b]);
        for (at, m) in code.blocks[b].code.iter().enumerate() {
            o.needs_card = !without_card[b].contains(&at);
            debug_assert!(!matches!(m.inst, Inst::Catch { .. }) || matches!(code.blocks[b].code.iter().nth_back(1), Some(m) if matches!(m.inst, Inst::Call(_))), "something between a call and the ways behind it");
            if m.inst.is_end() { o.end(&code.blocks, b, m, order.get(i + 1).copied()); continue; }
            let start = o.a.position();
            if let Inst::Call(callee) = m.inst { o.call(&code.blocks, b, callee, m); } else { o.node(m); }
            if m.inst.is_access() { o.access = start..o.a.position(); }
        }
    }
    o.emit_stubs();
    if let Some(l) = stack_overflow { o.a.stack_overflow(l); }
    let (unwind, deoptimization) = o.a.frame_exits(frame_size, env);
    let (entries, call_sites) = o.calls.finish(&mut o.a);
    // Blocks without code of their own aren't laid out; nothing jumps there.
    for b in 0..code.blocks.len() { if !order.contains(&b) { o.a.bind(o.labels[b]); } }
    for (info, handlers) in o.debug_info.iter_mut().zip(o.handlers) {
        info.handlers = handlers.into_iter().map(|(place, label)| (place, o.a.position_of(label))).collect();
    }
    let faults = o.faults.into_iter().map(|(access, label)| (access, o.a.position_of(label))).collect();
    let is_short = o.a.short_jumps();
    let code = CompiledCode { code: o.a.finish(), entries, call_sites, debug_info: o.debug_info, frame_size: frame_size as usize + 8, unwind, deoptimization,
        original_pc: original_pc as usize, faults, dependencies: vec![], objects: vec![] };
    (code, is_short)
}

/// Behind blocks that only jump on.
fn destination(blocks: &[Block], b: usize) -> usize {
    let mut to = b;
    // As many steps as there are blocks: a loop can be empty.
    for _ in 0..blocks.len() {
        match (&blocks[to].code[..], &blocks[to].succs[..]) { ([m], &[next]) if m.inst == Inst::Jump && next != to => to = next, _ => return to }
    }
    b
}

/// How often the way from `b` to its successor `s` is taken, as far as that is known: with one way
/// into the successor, as often as that runs.
fn taken(blocks: &[Block], b: usize, s: usize) -> f64 {
    if let [_] = blocks[s].preds[..] { return blocks[s].frequency; }
    match blocks[b].succs.iter().find(|&&o| o != s && blocks[o].preds.len() == 1) {
        Some(&other) => blocks[b].frequency - blocks[other].frequency,
        None => blocks[b].frequency,
    }
}

/// PhaseBlockLayout: traces of blocks along the edges that are taken most often.
fn lay_out(blocks: &[Block]) -> Vec<usize> {
    let mut is_reached = vec![false; blocks.len()];
    let mut todo = vec![0];
    let mut edges: Vec<(f64, usize, usize)> = vec![];
    while let Some(b) = todo.pop() {
        if std::mem::replace(&mut is_reached[b], true) { continue; }
        for &s in &blocks[b].succs {
            let to = destination(blocks, s);
            edges.push((taken(blocks, b, s), b, to));
            todo.push(to);
        }
    }
    edges.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    // By block: its trace.
    let mut trace_of: Vec<usize> = (0..blocks.len()).collect();
    let mut traces: Vec<Vec<usize>> = (0..blocks.len()).map(|b| if is_reached[b] { vec![b] } else { vec![] }).collect();
    for &(_, from, to) in &edges {
        let (t, u) = (trace_of[from], trace_of[to]);
        if t == u || to == 0 || traces[t].last() != Some(&from) || traces[u].first() != Some(&to) { continue; }
        let tail = std::mem::take(&mut traces[u]);
        for &b in &tail { trace_of[b] = t; }
        traces[t].extend(tail);
    }
    for trace in &mut traces { rotate_loops(blocks, trace); }
    let mut traces: Vec<_> = traces.into_iter().filter(|t| !t.is_empty()).collect();
    let hottest = |t: &[usize]| t.iter().map(|&b| blocks[b].frequency).fold(0.0, f64::max);
    traces.sort_by(|x, y| y.contains(&0).cmp(&x.contains(&0)).then(hottest(y).total_cmp(&hottest(x))));
    traces.concat()
}

/// Trace::backedge: a loop that ends with a jump back is turned so that a branch out of it is
/// at its end, and nothing in it jumps.
fn rotate_loops(blocks: &[Block], trace: &mut [usize]) {
    for end in 0..trace.len() {
        let last = trace[end];
        let &[back] = &blocks[last].succs[..] else { continue };
        let back = destination(blocks, back);
        let Some(start) = trace[..=end].iter().position(|&b| b == back) else { continue };
        // The method's entry stays first.
        if trace[start] == 0 { continue; }
        let leaves = |b: usize| matches!(blocks[b].code.last(), Some(m) if matches!(m.inst, Inst::Branch(..))) && blocks[b].succs.iter().any(|&s| !trace[start..=end].contains(&destination(blocks, s)));
        let Some(exit) = (start..end).rev().find(|&i| leaves(trace[i])) else { continue };
        trace[start..=end].rotate_left(exit + 1 - start);
    }
}

impl<'a> Output<'a> {
    fn register(&self, o: Operand) -> u8 { self.registers[o.value().expect("a value in a register").idx()].expect("a register for each live range") }
    fn reg(&self, o: Operand) -> Reg { REGS[self.register(o) as usize] }
    fn xmm(&self, o: Operand) -> Xmm { Xmm(self.register(o) - 16) }
    fn slot_offset(&self, slot: u32) -> i32 { self.arguments + 8 * slot as i32 }

    fn node(&mut self, m: &'a Machine) {
        let def = m.def.unwrap_or(Operand::Slot(0));
        let using = |i: usize| m.uses[i];
        match m.inst {
            Inst::Phi | Inst::Param(ArgLocation::Float(_), _) => {}
            Inst::Param(ArgLocation::Int(_), kind) => self.check_int(kind, def),
            Inst::Param(ArgLocation::Stack(n), kind) => {
                // Above rbp and the return address.
                let from = Mem::new(Reg::Rsp, self.frame_size + 16 + 8 * n as i32);
                if self.register(def) < 16 { self.a.mov(kind != Kind::Int, self.reg(def), from) } else { self.a.load_fp(true, self.xmm(def), from) }
            }
            Inst::Con(ty) => self.constant(ty, def),
            Inst::Copy(num) => self.copy(num, def, using(0)),
            Inst::Add { w } => {
                let (d, x, y) = (self.reg(def), self.reg(using(0)), self.reg(using(1)));
                if d == x { self.a.alu(w, Alu::Add, d, y) } else if d == y { self.a.alu(w, Alu::Add, d, x) } else { self.a.lea_w(w, d, Mem::indexed(x, y, 0, 0)) }
            }
            Inst::AddImm { w, imm } => {
                let (d, x) = (self.reg(def), self.reg(using(0)));
                if d == x { self.a.alu_imm(w, Alu::Add, d, imm) } else { self.a.lea_w(w, d, Mem::new(x, imm)) }
            }
            Inst::Lea { w, scale, disp } => self.a.lea_w(w, self.reg(def), Mem::indexed(self.reg(using(0)), self.reg(using(1)), scale, disp)),
            Inst::Alu { w, op } => self.a.alu(w, op, self.reg(def), self.reg(using(1))),
            Inst::AluImm { w, op, imm } => self.a.alu_imm(w, op, self.reg(def), imm),
            Inst::Mul { w } => self.a.imul(w, self.reg(def), self.reg(using(1))),
            Inst::MulImm { w, imm } => self.a.imul_imm(w, self.reg(def), self.reg(using(0)), imm),
            Inst::MulHigh => self.a.imul_wide(self.reg(using(1))),
            Inst::Shift { w, kind } => self.a.shift_cl(w, kind, self.reg(def)),
            Inst::ShiftImm { w, kind, count } => self.a.shift_imm(w, kind, self.reg(def), count),
            Inst::Neg { w } => self.a.neg(w, self.reg(def)),
            Inst::Divide { w, can_overflow } | Inst::Remainder { w, can_overflow } => self.a.divide(w, self.reg(using(1)), can_overflow),
            Inst::Extend(extension) => {
                let (d, x) = (self.reg(def), self.reg(using(0)));
                match extension {
                    Extension::Signed8 => self.a.movsx8(d, x),
                    Extension::Signed16 => self.a.movsx16(d, x),
                    Extension::Signed32 => self.a.movsxd(d, x),
                    Extension::Zero8 => self.a.movzx8(d, x),
                    Extension::Zero16 => self.a.movzx16(d, x),
                    Extension::Zero32 => self.a.mov(false, d, x),
                }
            }
            Inst::Float { double, op } => self.a.sse_to(double, op, self.xmm(def), self.xmm(using(0)), self.xmm(using(1))),
            Inst::FloatCon { double, op, bits } => {
                let constant = self.a.constant(bits);
                self.a.sse_to(double, op, self.xmm(def), self.xmm(using(0)), constant);
            }
            Inst::WithMemory(op, at) => {
                let from = self.memory(at, &m.uses[1..]);
                match op {
                    MemoryOp::Alu { w, op } => self.a.alu(w, op, self.reg(def), from),
                    MemoryOp::Mul { w } => self.a.imul(w, self.reg(def), from),
                    MemoryOp::Float { double, op } => self.a.sse_to(double, op, self.xmm(def), self.xmm(using(0)), from),
                }
            }
            Inst::FloatNeg { double } if has_avx() => self.a.mask_to(MaskOp::Xor, self.xmm(def), self.xmm(using(0)), if double { 1 << 63 } else { 0x8000_0000_8000_0000 }),
            Inst::FloatAbs { double } if has_avx() => self.a.mask_to(MaskOp::And, self.xmm(def), self.xmm(using(0)), if double { u64::MAX >> 1 } else { 0x7fff_ffff_7fff_ffff }),
            Inst::FloatNeg { double } => {
                self.a.mov_imm(SCRATCH, if double { i64::MIN } else { 1 << 31 });
                self.a.mov_to_xmm(double, FPU_SCRATCH, SCRATCH);
                self.a.xorps(self.xmm(def), FPU_SCRATCH);
            }
            Inst::FloatAbs { double } => {
                self.a.mov_imm(SCRATCH, if double { i64::MAX } else { i32::MAX as i64 });
                self.a.mov_to_xmm(double, FPU_SCRATCH, SCRATCH);
                self.a.andps(self.xmm(def), FPU_SCRATCH);
            }
            Inst::Abs { w } => {
                let d = self.reg(def);
                self.a.mov(w, SCRATCH, d);
                self.a.neg(w, d);
                self.a.cmov(w, Cc::Less, d, SCRATCH);
            }
            Inst::MinMax { w, is_max } => {
                let (d, y) = (self.reg(def), self.reg(using(1)));
                self.a.alu(w, Alu::Cmp, d, y);
                self.a.cmov(w, if is_max { Cc::Less } else { Cc::Greater }, d, y);
            }
            Inst::CountBits { w, op } => self.a.count_bits(w, op, self.reg(def), self.reg(using(0))),
            Inst::ReverseBytes { w } => self.a.bswap(w, self.reg(def)),
            Inst::Round(mode) => {
                let (d, x) = (self.xmm(def), self.xmm(using(0)));
                // It keeps the upper part.
                if d != x { self.a.xorps(d, d); }
                self.a.roundsd(d, x, mode as u8);
            }
            Inst::Math(function) => self.call_function(function),
            Inst::Sqrt => self.a.sse(true, Sse::Sqrt, self.xmm(def), self.xmm(using(0))),
            Inst::Move { from } => {
                let w = from.has_64_bits();
                if from.is_float() { self.a.mov_from_xmm(w, self.reg(def), self.xmm(using(0))) } else { self.a.mov_to_xmm(w, self.xmm(def), self.reg(using(0))) }
            }
            Inst::Thread => self.a.mov(true, self.reg(def), THREAD),
            Inst::IntToFloat { w, double } => {
                // The instruction keeps the upper part, and so would have to wait for the last
                // write to it.
                let d = self.xmm(def);
                self.a.xorps(d, d);
                self.a.cvt_int_to_fp(double, w, d, self.reg(using(0)));
            }
            Inst::FloatToInt { w, double } => {
                let (dst, src) = (self.reg(def), self.xmm(using(0)));
                self.a.cvt_fp_to_int(double, w, dst, src);
                // The least number, the only one from which subtracting 1 overflows.
                self.a.alu_imm(w, Alu::Cmp, dst, 1);
                let (entry, back) = (self.a.new_label(), self.a.new_label());
                self.a.jcc(Cc::Overflow, entry);
                self.a.bind(back);
                self.stubs.push(Stub::Saturate { entry, back, double, w, src, dst });
            }
            Inst::FloatToFloat { double } => self.a.cvt_fp(double, self.xmm(def), self.xmm(using(0))),
            Inst::Order(c) => {
                self.compare(c, &m.uses);
                let (d, done) = (self.reg(def), self.a.new_label());
                self.a.mov_imm(d, -1i32 as u32 as i64);
                // Not a number is less.
                self.a.jcc(condition(c.of, Test::Lt), done);
                self.a.setcc(Cc::NotEqual, d);
                self.a.movzx8(d, d);
                self.a.bind(done);
            }
            Inst::Set(c, test) => {
                self.compare(c, &m.uses);
                let d = self.reg(def);
                self.a.setcc(condition(c.of, test), d);
                if let (Compared::Float { .. }, Test::Eq | Test::Ne) = (c.of, test) {
                    // Zero is also set if they are unordered.
                    let (parity, op) = if test == Test::Eq { (Cc::NoParity, Alu::And) } else { (Cc::Parity, Alu::Or) };
                    self.a.setcc(parity, SCRATCH);
                    self.a.alu(false, op, d, SCRATCH);
                }
                self.a.movzx8(d, d);
            }
            Inst::Choose(kind, c, test) => {
                self.compare(c, &m.uses[2..]);
                let is_unordered = matches!(c.of, Compared::Float { .. }) && test == Test::Ne;
                let cc = condition(c.of, test);
                if kind.is_float() && !matches!(c.of, Compared::Float { .. }) && std::arch::is_x86_feature_detected!("avx") {
                    // Without a jump: the highest bit of the mask tells which one to take.
                    self.a.setcc(cc, SCRATCH);
                    self.a.shift_imm(true, ShiftKind::Shl, SCRATCH, if kind == Kind::Double { 63 } else { 31 });
                    self.a.mov_to_xmm(true, FPU_SCRATCH, SCRATCH);
                    let (d, yes, opcode) = (self.xmm(def), self.xmm(using(1)), if kind == Kind::Double { 0x4b } else { 0x4a });
                    return self.a.vector_imm(false, VexOp { prefix: Some(0x66), map: 3, opcode }, d.0, d, yes, FPU_SCRATCH.0 << 4);
                }
                if kind.is_float() {
                    // cmovD_reg
                    let (take, done) = (self.a.new_label(), self.a.new_label());
                    if is_unordered { self.a.jcc(Cc::Parity, take); }
                    self.a.jcc(condition(c.of, test.negate()), done);
                    self.a.bind(take);
                    self.a.movaps(self.xmm(def), self.xmm(using(1)));
                    return self.a.bind(done);
                }
                let (w, d, yes) = (kind.has_64_bits(), self.reg(def), self.reg(using(1)));
                self.a.cmov(w, cc, d, yes);
                if is_unordered { self.a.cmov(w, Cc::Parity, d, yes); }
            }
            Inst::Vector(op, kind) => self.vector(op, kind, def, &m.uses),
            Inst::ConvertVector { from, to, signed } => self.convert_vector(from, to, signed, def, using(0)),
            Inst::ZeroUpper => self.a.vzeroupper(),
            Inst::SafePoint => {
                let (entry, back) = (self.a.new_label(), self.a.new_label());
                let poll = self.a.safepoint_poll();
                self.faults.push((poll, entry));
                self.a.bind(back);
                self.stubs.push(Stub::Safepoint { entry, back, node: m });
            }
            Inst::Load(cell, address) => self.load(cell, address, def, &m.uses),
            Inst::Store(cell, address, imm) => self.store(cell, address, imm, &m.uses[..m.operands]),
            Inst::IsInstance(class) => self.is_instance(class, m),
            Inst::MemBar(bar) => if let Bar::Fence { is_full: true } | Bar::After { is_store: true } = bar { self.a.store_load_barrier() },
            Inst::StoreArgument(n) => {
                let to = Mem::new(Reg::Rsp, 8 * n as i32);
                if self.register(using(0)) < 16 { self.a.store(true, to, self.reg(using(0))) } else { self.a.store_fp(true, to, self.xmm(using(0))) }
            }
            // It is there.
            Inst::CallResult(kind) => self.check_int(kind, def),
            Inst::CaughtException => self.a.load_exception(self.reg(def)),
            Inst::Call(_) | Inst::Branch(..) | Inst::NullCheck { .. } | Inst::Jump | Inst::Return | Inst::Trap(_) | Inst::Catch { .. } => unreachable!("not one on its own"),
        }
    }

    /// `next`: the block that is laid out behind.
    fn end(&mut self, blocks: &[Block], b: usize, m: &Machine, next: Option<usize>) {
        match m.inst {
            Inst::Branch(c, test) => {
                let [yes, no] = [0, 1].map(|i| destination(blocks, blocks[b].succs[i]));
                self.compare(c, &m.uses);
                // With a jump behind the branch, that is for the way that is taken less often.
                let [often, rarely] = [0, 1].map(|i| taken(blocks, b, blocks[b].succs[i]));
                let (test, to, otherwise) = if next == Some(yes) || next != Some(no) && often < rarely { (test.negate(), no, yes) } else { (test, yes, no) };
                let (target, other) = (self.labels[to], self.labels[otherwise]);
                match (c.of, test) {
                    (Compared::Float { .. }, Test::Eq) => { self.a.jcc(Cc::Parity, other); self.a.jcc(Cc::Equal, target); }
                    (Compared::Float { .. }, Test::Ne) => { self.a.jcc(Cc::Parity, target); self.a.jcc(Cc::NotEqual, target); }
                    _ => self.a.jcc(condition(c.of, test), target),
                }
                if next != Some(otherwise) { self.a.jmp(other); }
            }
            Inst::NullCheck { null } => {
                let [null, object] = [null, 1 - null].map(|i| destination(blocks, blocks[b].succs[i]));
                self.faults.push((self.access.clone(), self.labels[null]));
                if next != Some(object) { self.a.jmp(self.labels[object]); }
            }
            Inst::Jump => {
                let to = destination(blocks, blocks[b].succs[0]);
                if next != Some(to) { self.a.jmp(self.labels[to]); }
            }
            Inst::Return => {
                self.a.remove_frame(self.frame_size);
                self.a.ret();
            }
            Inst::Trap(reason) => {
                self.a.store_imm(true, Mem::new(Reg::Rsp, 0), reason as i32);
                self.call_vm(VmCall::UncommonTrap, m);
            }
            // The handlers are for the runtime.
            Inst::Catch { returns } => if returns {
                let to = destination(blocks, blocks[b].succs[0]);
                if next != Some(to) { self.a.jmp(self.labels[to]); }
            },
            _ => unreachable!("not the end of a block"),
        }
    }

    fn compare(&mut self, c: Comparison, uses: &[Operand]) {
        match (c.of, c.with) {
            (Compared::Float { double }, With::Constant(bits)) => {
                let constant = self.a.constant(bits);
                self.a.ucomis(double, self.xmm(uses[0]), constant);
            }
            (Compared::Float { double }, _) => self.a.ucomis(double, self.xmm(uses[0]), self.xmm(uses[1])),
            (Compared::Bits { w }, With::Immediate(imm)) => self.a.test_imm(w, self.reg(uses[0]), imm),
            (Compared::Bits { w }, _) => self.a.test(w, self.reg(uses[0]), self.reg(uses[1])),
            (Compared::Signed { w }, With::Immediate(0)) => { let x = self.reg(uses[0]); self.a.test(w, x, x) }
            (Compared::Signed { w } | Compared::Unsigned { w }, With::Immediate(imm)) => self.a.alu_imm(w, Alu::Cmp, self.reg(uses[0]), imm),
            (Compared::Signed { w } | Compared::Unsigned { w }, _) => self.a.alu(w, Alu::Cmp, self.reg(uses[0]), self.reg(uses[1])),
        }
    }

    /// An int from other code must have an upper half as `Address::is_int` needs it.
    fn check_int(&mut self, kind: Kind, int: Operand) {
        if !cfg!(debug_assertions) || kind != Kind::Int { return; }
        let (int, fine) = (self.reg(int), self.a.new_label());
        for is_negative in [false, true] {
            if is_negative { self.a.movsxd(SCRATCH, int) } else { self.a.mov(false, SCRATCH, int) }
            self.a.alu(true, Alu::Cmp, SCRATCH, int);
            self.a.jcc(Cc::Equal, fine);
        }
        self.a.ud2();
        self.a.bind(fine);
    }

    /// The memory at an address. One without a base is in SCRATCH, and the first of the other
    /// operands is the index.
    fn memory(&mut self, at: Address, uses: &[Operand]) -> Mem {
        if cfg!(debug_assertions) && at.is_int {
            let (index, fine) = (self.reg(uses[at.base as usize]), self.a.new_label());
            self.a.mov(false, SCRATCH, index);
            self.a.alu(true, Alu::Cmp, SCRATCH, index);
            self.a.jcc(Cc::Equal, fine);
            self.a.ud2();
            self.a.bind(fine);
        }
        let base = if at.base { self.reg(uses[0]) } else { self.a.mov_imm(SCRATCH, at.disp); SCRATCH };
        let disp = if at.base { i32::try_from(at.disp).expect("an offset in an object") } else { 0 };
        if at.index { Mem::indexed(base, self.reg(uses[at.base as usize]), at.scale, disp) } else { Mem::new(base, disp) }
    }
    fn load(&mut self, cell: Cell, at: Address, def: Operand, uses: &[Operand]) {
        let from = self.memory(at, uses);
        if let Cell::Vector(..) = cell { return self.a.load_vector(1 << cell.log2_size(), self.xmm(def), from); }
        if cell.kind().is_float() { return self.a.load_fp(cell == Cell::Double, self.xmm(def), from); }
        let to = self.reg(def);
        match cell {
            Cell::Bool | Cell::UByte => self.a.load_zx8(to, from),
            Cell::Byte => self.a.load_sx8(to, from),
            Cell::Char => self.a.movzx16(to, from),
            Cell::Short => self.a.movsx16(to, from),
            Cell::Narrow => self.a.load_heap_oop(to, from),
            cell => self.a.mov(cell.log2_size() == 3, to, from),
        }
    }
    fn store(&mut self, cell: Cell, at: Address, imm: Option<i32>, uses: &[Operand]) {
        let to = self.memory(at, uses);
        if let Some(imm) = imm {
            return match cell.log2_size() {
                0 => self.a.store8_imm(to, imm as i8),
                1 => self.a.store16_imm(to, imm as i16),
                // Null needs no card.
                size => self.a.store_imm(size == 3, to, imm),
            };
        }
        let value = uses[at.operands()];
        if let Cell::Vector(..) = cell { return self.a.store_vector(1 << cell.log2_size(), to, self.xmm(value)); }
        if cell.kind().is_float() { return self.a.store_fp(cell == Cell::Double, to, self.xmm(value)); }
        let value = self.reg(value);
        match cell {
            Cell::Bool | Cell::Byte => self.a.store8(to, value),
            Cell::Char | Cell::Short => self.a.store16(to, value),
            Cell::Narrow => {
                self.a.store_heap_oop(to, value);
                if self.needs_card { self.a.card_mark(to); }
            }
            cell => self.a.store(cell.log2_size() == 3, to, value),
        }
    }

    /// Code behind the rest that calls the VM: where it starts, and where it comes back to.
    fn slow_path(&mut self, call: VmCall, class: Option<*const ClassFile>, result: Option<Reg>, node: &'a Machine) -> (Label, Label) {
        let (entry, back) = (self.a.new_label(), self.a.new_label());
        self.stubs.push(Stub::Vm { entry, back, call, class, result, node });
        (entry, back)
    }

    /// MacroAssembler::check_klass_subtype
    fn is_instance(&mut self, class: Option<*const ClassFile>, m: &'a Machine) {
        const SUB: Reg = Reg::Rax;
        let (obj, dst) = (self.reg(m.uses[0]), self.reg(m.def.expect("a result")));
        // The class is the second operand, and the first argument.
        let (unknown, back) = self.slow_path(VmCall::InstanceOf, class, Some(dst), m);
        let is = self.a.new_label();
        self.a.mov(false, SUB, Mem::new(obj, KLASS_OFFSET));
        match class {
            Some(class) => self.a.subtype_check(SUB, class, is, unknown),
            None => { let class = self.reg(m.uses[1]); self.a.klass_subtype_check(SUB, class, is, unknown) }
        }
        self.a.mov_imm(dst, 0);
        self.a.jmp(back);
        self.a.bind(is);
        self.a.mov_imm(dst, 1);
        self.a.bind(back);
    }

    fn call(&mut self, blocks: &[Block], block: usize, callee: Callee, m: &'a Machine) {
        const RESULT_PLACE: Reg = Reg::Rax;
        const TEMP: Reg = Reg::Rcx;
        // Those that only throw have no way behind them.
        let normal = matches!(blocks[block].code.last(), Some(end) if end.inst == Inst::Catch { returns: true }) as usize;
        let handlers: Vec<_> = m.handlers.iter().enumerate()
            .map(|(i, &place)| (place, self.labels[destination(blocks, blocks[block].succs[normal + i])])).collect();
        let first = self.stubs.len();
        match callee {
            Callee::Java(target) => {
                self.calls.call_target(&mut self.a, target);
                self.add_debug_info(m, handlers);
                return;
            }
            Callee::Leaf(function) => return self.call_function(function),
            Callee::CopyElements(cell) => return self.copy_elements(cell),
            Callee::ArraysEqual { log2_size, can_be_null } => return arrays::arrays_equal(&mut self.a, log2_size, can_be_null),
            Callee::ArrayHash(elem) => return arrays::array_hash(&mut self.a, elem),
            Callee::Sort { function, elem, offset } => return self.sort(function, elem, offset, m.operands),
            Callee::CompareAndSet(cell) => return self.compare_and_set(cell, &m.uses),
            Callee::GetAndUpdate(cell, update) => return self.get_and_update(cell, update, &m.uses),
            Callee::ArrayCopy(method) => {
                let (entry, back) = (self.a.new_label(), self.a.new_label());
                for (i, &arg) in m.uses[..m.operands].iter().enumerate() { let r = self.reg(arg); self.a.store(true, Mem::new(Reg::Rsp, 8 * i as i32), r); }
                self.a.mov(true, Reg::Rdi, THREAD);
                self.call_function(generic_arraycopy as usize);
                self.a.test(false, Reg::Rax, Reg::Rax);
                self.a.jcc(Cc::Equal, entry);
                self.a.bind(back);
                self.stubs.push(Stub::ArrayCopy { entry, back, method, node: m });
            }
            Callee::Vm(call) => {
                self.pass_arguments(None, m);
                self.call_vm(call, m);
                self.a.mov(true, RESULT_PLACE, RESULT);
                *self.handlers.last_mut().expect("of the call") = handlers;
                return;
            }
            Callee::NewInstance(class) => {
                let (slow, back) = self.slow_path(VmCall::NewInstance, Some(class), Some(RESULT_PLACE), m);
                if self.env.fast_allocation { self.a.allocate_object(class, RESULT_PLACE, INSTANCE_PREFETCH_LINES, slow) } else { self.a.jmp(slow) }
                self.a.bind(back);
            }
            Callee::NewArray { class, is_zeroed } => {
                let (slow, back) = self.slow_path(VmCall::NewArray, Some(class), Some(RESULT_PLACE), m);
                let length = self.reg(m.uses[0]);
                if self.env.fast_allocation { self.a.allocate_array(class, length, RESULT_PLACE, ARRAY_PREFETCH_LINES, is_zeroed, slow) } else { self.a.jmp(slow) }
                self.a.bind(back);
            }
            Callee::MonitorEnter => {
                let (slow, back) = self.slow_path(VmCall::MonitorEnter, None, None, m);
                self.a.lock_object(self.reg(m.uses[0]), TEMP, slow);
                self.a.bind(back);
            }
            Callee::MonitorExit => {
                let (slow, back) = self.slow_path(VmCall::MonitorExit, None, None, m);
                self.a.unlock_object(self.reg(m.uses[0]), TEMP, slow);
                self.a.bind(back);
            }
            Callee::StoreCheck => {
                let (slow, back) = self.slow_path(VmCall::StoreCheck, None, None, m);
                let (array, value) = (self.reg(m.uses[0]), self.reg(m.uses[1]));
                self.a.test(true, value, value);
                self.a.jcc(Cc::Equal, back);
                self.a.store_check(value, array, [RESULT_PLACE, TEMP], back, slow);
                self.a.bind(back);
            }
        }
        debug_assert_eq!(self.stubs.len(), first + 1);
        self.stub_handlers.insert(first, handlers);
    }

    fn call_function(&mut self, function: usize) {
        self.a.mov_imm(SCRATCH, function as i64);
        self.a.call(SCRATCH);
    }

    /// Of a call of the arraycopy stubs: the addresses, and how much.
    fn copy_elements(&mut self, cell: Cell) {
        let [from, from_index, to, to_index, count] = COPY_PLACES;
        // The upper half of an int's register has no meaning.
        for r in [from_index, to_index, count] { self.a.mov(false, r, r); }
        let scale = cell.log2_size() as u8;
        for (array, index) in [(from, from_index), (to, to_index)] { self.a.lea(array, Mem::indexed(array, index, scale, array_base_offset(scale as usize) as i32)); }
        if cell == Cell::Narrow { return self.call_function(copy_references as usize); }
        if scale > 0 { self.a.shift_imm(true, ShiftKind::Shl, count, scale); }
        self.call_function(libc::memmove as usize);
    }

    /// OptoRuntime::array_sort_Type and array_partition_Type
    fn sort(&mut self, function: usize, elem: ElemType, offset: i32, operands: usize) {
        let [array, _, _, result, _, last_pivot] = SORT_PLACES;
        self.a.lea(array, Mem::new(array, offset));
        if operands == SORT_PLACES.len() {
            self.a.lea(result, Mem::new(result, ElemType::Int.base_offset() as i32));
            self.a.store(true, Mem::new(Reg::Rsp, 0), last_pivot);
        }
        // The numbers of globalDefinitions.hpp.
        self.a.mov_imm(Reg::Rsi, match elem { ElemType::Float => 6, ElemType::Double => 7, ElemType::Int => 10, ElemType::Long => 11, _ => unreachable!("no function sorts them") });
        self.call_function(function);
    }

    /// LibraryCallKit's LoadStore nodes, as x86_64.ad has them. Being locked they are full
    /// barriers, too.
    fn compare_and_set(&mut self, cell: Cell, uses: &[Operand]) {
        let (at, new) = (Mem::indexed(self.reg(uses[0]), self.reg(uses[1]), 0, 0), self.reg(uses[3]));
        if cell == Cell::Narrow {
            self.a.shift_imm(true, ShiftKind::Shr, Reg::Rax, compressed_oops::SHIFT as u8);
            self.a.mov(true, SCRATCH, new);
            self.a.shift_imm(true, ShiftKind::Shr, SCRATCH, compressed_oops::SHIFT as u8);
            self.a.lock_cmpxchg(false, at, SCRATCH);
        } else {
            self.a.lock_cmpxchg(cell == Cell::Long, at, new);
        }
        self.a.setcc(Cc::Equal, Reg::Rax);
        self.a.movzx8(Reg::Rax, Reg::Rax);
        if cell == Cell::Narrow { self.a.card_mark(at); }
    }
    fn get_and_update(&mut self, cell: Cell, update: Update, uses: &[Operand]) {
        const VALUE: Reg = Reg::Rax;
        let at = Mem::indexed(self.reg(uses[0]), self.reg(uses[1]), 0, 0);
        match update {
            Update::Add => self.a.lock_xadd(cell == Cell::Long, at, VALUE),
            Update::Set if cell == Cell::Narrow => {
                self.a.shift_imm(true, ShiftKind::Shr, VALUE, compressed_oops::SHIFT as u8);
                self.a.xchg(false, at, VALUE);
                self.a.shift_imm(true, ShiftKind::Shl, VALUE, compressed_oops::SHIFT as u8);
                self.a.card_mark(at);
            }
            Update::Set => self.a.xchg(cell == Cell::Long, at, VALUE),
        }
    }

    fn pass_arguments(&mut self, class: Option<*const ClassFile>, m: &Machine) {
        if let Some(class) = class {
            self.a.mov_imm(SCRATCH, class as i64);
            self.a.store(true, Mem::new(Reg::Rsp, 0), SCRATCH);
        }
        let mut args: Vec<_> = m.uses[..m.operands].to_vec();
        // The class comes first there.
        if m.inst == Inst::IsInstance(None) { args.reverse(); }
        for (i, &arg) in args.iter().enumerate() {
            let r = self.reg(arg);
            self.a.store(true, Mem::new(Reg::Rsp, 8 * (i + class.is_some() as usize) as i32), r);
        }
    }

    fn constant(&mut self, ty: Type, def: Operand) {
        if let Some(address) = ty.as_object() {
            // The collector updates it.
            self.a.mov_imm(SCRATCH, address as i64);
            return self.a.mov(true, self.reg(def), Mem::new(SCRATCH, 0));
        }
        let bits = ty.constant_bits().expect("a constant");
        match ty.kind().expect("a number") {
            Kind::Int => self.a.mov_imm(self.reg(def), bits as u32 as i64),
            Kind::Long | Kind::Ref | Kind::Raw => self.a.mov_imm(self.reg(def), bits as i64),
            _ if bits == 0 => { let d = self.xmm(def); self.a.xorps(d, d) }
            num => { let constant = self.a.constant(bits); self.a.load_fp(num.has_64_bits(), self.xmm(def), constant) }
        }
    }

    /// The rules of x86.ad for vectors.
    fn vector(&mut self, op: VectorOp, kind: Kind, def: Operand, uses: &[Operand]) {
        let Kind::Vector(lane, count) = kind else { unreachable!("{kind:?} isn't of vectors") };
        // All 32 bytes, or up to 16.
        let is_long = (count as u32) << lane.log2_size() > 16;
        let prefix = if lane == Lane::Float { None } else { Some(0x66) };
        let by_lane = |of: [u8; 4]| VexOp { prefix: Some(0x66), map: 1, opcode: of[lane.log2_size() as usize] };
        let is_float = lane.kind().is_float();
        let float = |opcode| VexOp { prefix, map: 1, opcode };
        let int = |map, opcode| VexOp { prefix: Some(0x66), map, opcode };
        let binary = match op {
            VectorOp::First => return match lane {
                Lane::Float | Lane::Double => self.a.movaps(self.xmm(def), self.xmm(uses[0])),
                _ => self.a.mov_from_xmm(lane == Lane::Long, self.reg(def), self.xmm(uses[0])),
            },
            VectorOp::Replicate | VectorOp::Index(_) => {
                let d = self.xmm(def);
                let from = if is_float { self.xmm(uses[0]) } else { self.a.mov_to_xmm(lane == Lane::Long, d, self.reg(uses[0])); d };
                let opcode = match lane { Lane::Byte => 0x78, Lane::Short => 0x79, Lane::Int => 0x58, Lane::Long => 0x59, Lane::Float => 0x18, Lane::Double => 0x19 };
                // vbroadcastsd is only there for 32 bytes, vmovddup does it for 16.
                let replicate = if lane == Lane::Double && !is_long { VexOp { prefix: Some(0xf2), map: 1, opcode: 0x12 } } else { int(2, opcode) };
                self.a.vector(is_long, replicate, d, Xmm(0), from);
                if let VectorOp::Index(by) = op {
                    // Bytes that become ints.
                    let steps = self.a.constant(u64::from_le_bytes(std::array::from_fn(|i| (i as i8).wrapping_mul(by) as u8)));
                    self.a.vector_from_constant(is_long, int(2, 0x21), FPU_SCRATCH, steps);
                    self.a.vector(is_long, int(1, 0xfe), d, d, FPU_SCRATCH);
                }
                return;
            }
            VectorOp::Shl(by) | VectorOp::Shr(by) | VectorOp::Ushr(by) => {
                let kind = match op { VectorOp::Shl(_) => 6, VectorOp::Shr(_) => 4, _ => 2 };
                return self.a.vector_imm(is_long, by_lane([0, 0x71, 0x72, 0x73]), kind, self.xmm(def), self.xmm(uses[0]), by);
            }
            VectorOp::Upper => return self.a.vector_imm(true, int(3, 0x39), self.xmm(uses[0]).0, Xmm(0), self.xmm(def), 1),
            VectorOp::Shuffle(order) => return self.a.vector_imm(is_long, int(1, 0x70), self.xmm(def).0, Xmm(0), self.xmm(uses[0]), order),
            VectorOp::Sqrt => return self.a.vector(is_long, float(0x51), self.xmm(def), Xmm(0), self.xmm(uses[0])),
            VectorOp::Convert { .. } => unreachable!("another instruction"),
            VectorOp::Blend => {
                let mask = self.xmm(uses[0]).0 << 4;
                return self.a.vector_imm(is_long, int(3, 0x4c), self.xmm(def).0, self.xmm(uses[1]), self.xmm(uses[2]), mask);
            }
            VectorOp::Equal => if lane == Lane::Long { int(2, 0x29) } else { by_lane([0x74, 0x75, 0x76, 0]) },
            VectorOp::Greater => if lane == Lane::Long { int(2, 0x37) } else { by_lane([0x64, 0x65, 0x66, 0]) },
            VectorOp::Add if is_float => float(0x58),
            VectorOp::Sub if is_float => float(0x5c),
            VectorOp::Mul if is_float => float(0x59),
            VectorOp::Div => float(0x5e),
            VectorOp::Add => by_lane([0xfc, 0xfd, 0xfe, 0xd4]),
            VectorOp::Sub => by_lane([0xf8, 0xf9, 0xfa, 0xfb]),
            VectorOp::Mul => if lane == Lane::Short { int(1, 0xd5) } else { int(2, 0x40) },
            VectorOp::And => int(1, 0xdb),
            VectorOp::Or => int(1, 0xeb),
            VectorOp::Xor => int(1, 0xef),
            VectorOp::Min => int(2, 0x39),
            VectorOp::Max => int(2, 0x3d),
        };
        self.a.vector(is_long, binary, self.xmm(def), self.xmm(uses[0]), self.xmm(uses[1]));
    }
    fn convert_vector(&mut self, from: Kind, to: Kind, signed: bool, def: Operand, x: Operand) {
        let (Kind::Vector(from, _), Kind::Vector(to, count)) = (from, to) else { unreachable!("not of vectors") };
        let is_long = (count as u32) << to.log2_size() > 16;
        let extension = |opcode: u8| VexOp { prefix: Some(0x66), map: 2, opcode: opcode + if signed { 0 } else { 0x10 } };
        let op = match (from, to) {
            (Lane::Byte, Lane::Int) => extension(0x21),
            (Lane::Short, Lane::Int) => extension(0x23),
            (Lane::Int, Lane::Long) => extension(0x25),
            (Lane::Int, Lane::Double) => VexOp { prefix: Some(0xf3), map: 1, opcode: 0xe6 },
            (Lane::Int, Lane::Float) => VexOp { prefix: None, map: 1, opcode: 0x5b },
            (Lane::Float, Lane::Double) => VexOp { prefix: None, map: 1, opcode: 0x5a },
            _ => unreachable!("{from:?} to {to:?}"),
        };
        self.a.vector(is_long, op, self.xmm(def), Xmm(0), self.xmm(x));
    }

    /// MachSpillCopyNode
    fn copy(&mut self, num: Kind, def: Operand, from: Operand) {
        let place = |o: &Self, slot| Mem::new(Reg::Rsp, o.slot_offset(slot));
        if let Kind::Vector(..) = num {
            return match (def, from) {
                (Operand::Slot(d), Operand::Slot(s)) => { self.a.load_vector(32, FPU_SCRATCH, place(self, s)); self.a.store_vector(32, place(self, d), FPU_SCRATCH) }
                (Operand::Slot(d), s) => self.a.store_vector(32, place(self, d), self.xmm(s)),
                (d, Operand::Slot(s)) => self.a.load_vector(32, self.xmm(d), place(self, s)),
                (d, s) if self.register(d) == self.register(s) => {}
                (d, s) => self.a.vector(true, VexOp::MOVE, self.xmm(d), Xmm(0), self.xmm(s)),
            };
        }
        match (def, from) {
            (Operand::Slot(d), Operand::Slot(s)) => {
                let (d, s) = (place(self, d), place(self, s));
                self.a.mov(true, SCRATCH, s);
                self.a.store(true, d, SCRATCH);
            }
            (Operand::Slot(d), s) if !num.is_float() => self.a.store(true, place(self, d), self.reg(s)),
            (Operand::Slot(d), s) => self.a.store_fp(true, place(self, d), self.xmm(s)),
            (d, Operand::Slot(s)) if !num.is_float() => self.a.mov(true, self.reg(d), place(self, s)),
            (d, Operand::Slot(s)) => self.a.load_fp(true, self.xmm(d), place(self, s)),
            (d, s) if self.register(d) == self.register(s) => {}
            (d, s) if !num.is_float() => self.a.mov(true, self.reg(d), self.reg(s)),
            (d, s) => self.a.movaps(self.xmm(d), self.xmm(s)),
        }
    }

    /// A call through a stub that saves the registers, where the values of the state are.
    fn call_vm(&mut self, call: VmCall, m: &Machine) {
        self.a.mov_imm(SCRATCH, self.env.stub(call) as i64);
        self.a.call(SCRATCH);
        self.add_debug_info(m, vec![]);
    }

    /// Process_OopMap_Node, for the call that ends here.
    fn add_debug_info(&mut self, m: &Machine, handlers: Handlers) {
        let place = |o: Operand| match o {
            Operand::Slot(slot) => self.slot_offset(slot),
            o => match self.register(o) { r if r < 16 => saved_register_offset(REGS[r as usize]), x => saved_float_register_offset(Xmm(x - 16)) },
        };
        let source = |value: StateValue| match value {
            StateValue::Constant(bits) => ValueSource::Constant(bits),
            StateValue::Use(u) => ValueSource::Frame(place(m.uses[u])),
            StateValue::Object(i) => ValueSource::Object(i),
        };
        let typed = |&(ty, value): &(BasicType, StateValue)| (ty, source(value));
        // The innermost one is first there.
        let scopes = || m.state.iter().rev();
        let is_left = m.handlers.is_empty() && m.state.last().is_some_and(|s| s.resume == Resume::Throw);
        let info = DebugInfo {
            pc_offset: self.a.position(),
            // A check that is no bytecode of its own can be anywhere in the method.
            positions: if m.state.is_empty() { Box::new([(self.method as *const _, 0)]) } else { scopes().map(|s| (s.method, s.bci)).collect() },
            locks: if m.state.is_empty() { Box::new([None]) } else { scopes().map(|s| s.lock.map(|u| place(m.uses[u]))).collect() },
            oops: m.oops.iter().map(|&o| place(o)).collect(),
            handlers: Box::default(),
            // Without a handler no frame goes on.
            states: scopes().filter(|_| !is_left).map(|s| FrameState {
                locals: s.locals.iter().map(|v| v.as_ref().map(typed)).collect(),
                stack: s.stack.iter().map(typed).collect(),
                resume: s.resume,
                locked: s.locked.clone(),
            }).collect(),
            objects: m.objects.iter().map(|o| ObjectValue { class: o.class, length: o.length, fields: o.fields.iter().map(|&(i, ty, value)| (i, ty, source(value))).collect(), cache: o.cache }).collect(),
        };
        self.debug_info.push(info);
        self.handlers.push(handlers);
    }

    fn emit_stubs(&mut self) {
        for (i, stub) in std::mem::take(&mut self.stubs).into_iter().enumerate() {
            match stub {
                Stub::Vm { entry, back, call, class, result, node } => {
                    self.a.bind(entry);
                    self.pass_arguments(class, node);
                    self.call_vm(call, node);
                    if let Some(handlers) = self.stub_handlers.remove(&i) { *self.handlers.last_mut().expect("of the call") = handlers; }
                    if let Some(r) = result { self.a.mov(true, r, RESULT); }
                    self.a.jmp(back);
                }
                Stub::Safepoint { entry, back, node } => {
                    self.a.bind(entry);
                    self.call_vm(VmCall::Safepoint, node);
                    self.a.jmp(back);
                }
                Stub::ArrayCopy { entry, back, method, node } => {
                    self.a.bind(entry);
                    for (i, &arg) in node.uses[..node.operands].iter().enumerate() { let r = self.reg(arg); self.a.mov(true, r, Mem::new(Reg::Rsp, 8 * i as i32)); }
                    self.calls.call_target(&mut self.a, CallTarget::Method(method));
                    let handlers = self.stub_handlers.remove(&i).unwrap_or_default();
                    self.add_debug_info(node, handlers);
                    self.a.jmp(back);
                }
                Stub::Saturate { entry, back, double, w, src, dst } => {
                    self.a.bind(entry);
                    self.a.saturate(double, w, src, dst, back);
                }
            }
        }
    }
}

/// The condition of a jump behind a comparison. That of floating-point values sets the flags
/// as one of unsigned integers, and carry also if they are unordered.
fn condition(of: Compared, test: Test) -> Cc {
    let is_unsigned = matches!(of, Compared::Unsigned { .. } | Compared::Float { .. });
    match (test, is_unsigned) {
        (Test::Eq, _) => Cc::Equal,
        (Test::Ne, _) => Cc::NotEqual,
        (Test::Lt, false) => Cc::Less,
        (Test::Ge, false) => Cc::GreaterEqual,
        (Test::Gt, false) => Cc::Greater,
        (Test::Le, false) => Cc::LessEqual,
        (Test::Lt, true) => Cc::Below,
        (Test::Ge, true) => Cc::AboveEqual,
        (Test::Gt, true) => Cc::Above,
        (Test::Le, true) => Cc::BelowEqual,
    }
}
