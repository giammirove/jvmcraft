//! Abstract-interpreter dataflow for GenerateOopMap. Ported 1:1 from HotSpot
//! `generateOopMap.cpp` (`interp_all`/`interp_bb`/`interp1`, the `pp*` helpers,
//! `do_field`/`do_method`/`do_astore`/`do_ldc`/`do_checkcast`/`do_multianewarray`,
//! `merge_state_into_bb`, `setup_method_entry_state`).
//!
//! Computes, per basic block, the entry cell-state vector (locals + operand
//! stack), reaching a fixpoint. From any block's state we replay instructions to
//! get the exact oop map (which locals/stack slots are references) at a target
//! bci — the precise GC roots for a frame stopped there.
//!
//! Scope of this step: the full standard bytecode set. `jsr`/`ret` return
//! addresses are modeled as `addr` cells (never reported as oops — safe).
//! The monitors that a method holds are tracked, too (HotSpot `GeneratePairingInfo`):
//! where each `monitorexit` surely leaves what was entered last, it can't throw, and
//! a compiler can reason about the locks. Exception edges:
//! at every trappable bytecode inside a try-range, the CURRENT live locals are
//! merged into the covering handler block (stack reset to a single exception
//! ref) — see `do_exception_edge`. Handlers are NOT pre-seeded with entry
//! locals (that would drop locals first assigned inside the try-block).

use super::basicblock::{build_basic_blocks, block_containing, BasicBlock, HandlerPc, BAD_MONITORS};
use super::bytecodes::{self, instruction_length_at};
use super::cell::CellTypeState;

#[cfg(test)]
thread_local! {
    /// DIAG (tests): histogram of opcodes that triggered `got_error` in the
    /// abstract interpreter — i.e. opcodes our interp1 fails to model, which kill
    /// block reachability. Drained by the StackMapTable sweep to rank the
    /// remaining unmodeled opcodes across the whole JDK. See verify.rs.
    pub static GOT_ERROR_OPCODES: std::cell::RefCell<std::collections::BTreeMap<u8, usize>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// What a class needs to supply for field/method descriptor lookup at a CP index
/// (the engine is otherwise self-contained). Returned strings are JVM descriptors.
pub trait CpDescriptors {
    /// Field descriptor at constant-pool index `idx` (e.g. "I", "Ljava/lang/Object;").
    fn field_descriptor(&self, idx: u16) -> String;
    /// Method descriptor at constant-pool index `idx` (e.g. "(I[B)Ljava/lang/String;").
    /// `is_dynamic` distinguishes invokedynamic (u4 index) — caller passes the
    /// already-decoded index regardless.
    fn method_descriptor(&self, idx: u16, is_dynamic: bool) -> String;
    /// LDC result kind at CP index `idx`: true if it loads a reference (String,
    /// Class, MethodHandle, MethodType, or a reference-typed dynamic constant).
    fn ldc_is_reference(&self, idx: u16) -> bool;
}

/// The computed analysis for one method.
pub struct OopMapForMethod {
    blocks: Vec<BasicBlock>,
    max_locals: usize,
    max_stack: usize,
    max_monitors: usize,
    /// Each `monitorexit` is for the last `monitorenter`, and all are done when the
    /// method is left (HotSpot `monitor_safe`).
    pub monitor_safe: bool,
}

/// A reference oop map at a specific bci: which local slots and which operand
/// stack slots (0 = bottom of stack) hold references.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OopMapAtBci {
    pub local_refs: Vec<usize>,
    pub stack_refs: Vec<usize>,
    pub stack_height: usize,
}

struct Interp<'a, C: CpDescriptors> {
    code: &'a [u8],
    max_locals: usize,
    max_stack: usize,
    max_monitors: usize,
    cp: &'a C,
    // Working state: [0,max_locals) = vars, [max_locals, max_locals+max_stack) = stack,
    // and then the monitors.
    state: Vec<CellTypeState>,
    stack_top: i32,
    monitor_top: i32,
    monitor_safe: bool,
    got_error: bool,
}

// CTS "effect" string helpers (HotSpot's vCTS/rCTS/vvCTS... sentinel arrays).
fn v() -> CellTypeState { CellTypeState::VALUE }
fn r() -> CellTypeState { CellTypeState::REF }

impl<'a, C: CpDescriptors> Interp<'a, C> {
    fn vars_len(&self) -> usize { self.max_locals }

    #[inline] fn get_var(&mut self, n: usize) -> CellTypeState {
        if n >= self.max_locals { self.verify_error(); return v(); }
        self.state[n]
    }
    #[inline] fn set_var(&mut self, n: usize, cts: CellTypeState) {
        if n >= self.max_locals { self.verify_error(); return; }
        self.state[n] = cts;
    }
    #[inline] fn stack_at(&self, i: i32) -> CellTypeState { self.state[self.max_locals + i as usize] }
    #[inline] fn stack_set(&mut self, i: i32, cts: CellTypeState) { self.state[self.max_locals + i as usize] = cts; }

    fn pop(&mut self) -> CellTypeState {
        if self.stack_top <= 0 { self.verify_error(); return v(); }
        self.stack_top -= 1;
        self.stack_at(self.stack_top)
    }
    fn push(&mut self, cts: CellTypeState) {
        if self.stack_top as usize >= self.max_stack { self.verify_error(); return; }
        self.stack_set(self.stack_top, cts);
        self.stack_top += 1;
    }
    fn verify_error(&mut self) { self.got_error = true; }

    // ── Monitors (1:1) ───────────────────────────────────────────────────────
    /// What HotSpot reports as a monitor mismatch.
    fn monitor_mismatch(&mut self) {
        self.monitor_safe = false;
        self.monitor_top = BAD_MONITORS;
    }
    fn monitors(&self) -> std::ops::Range<usize> {
        let base = self.max_locals + self.max_stack;
        base..base + self.monitor_top.max(0) as usize
    }
    fn replace_all_matches(&mut self, matching: CellTypeState, replacement: CellTypeState) {
        let values = 0..self.max_locals + self.stack_top as usize;
        for i in values.chain(self.monitors()) { if matching.equal(self.state[i]) { self.state[i] = replacement; } }
    }
    fn do_monitorenter(&mut self, bci: usize) {
        let actual = self.pop();
        if self.monitor_top == BAD_MONITORS { return; }
        // Nested locks of one object.
        if actual.is_lock_reference() { return self.monitor_mismatch(); }
        let lock = CellTypeState::make_lock_ref(bci as i32);
        if actual.is_info_top() { return; }
        self.replace_all_matches(actual, lock);
        // One `monitorenter` that is executed again and again.
        if self.monitor_top as usize >= self.max_monitors { return self.monitor_mismatch(); }
        let top = self.monitors().end;
        self.state[top] = lock;
        self.monitor_top += 1;
    }
    fn do_monitorexit(&mut self, bci: usize) {
        let actual = self.pop();
        if self.monitor_top == BAD_MONITORS { return; }
        if self.monitor_top == 0 { return self.monitor_mismatch(); }
        self.monitor_top -= 1;
        let expected = self.state[self.monitors().end];
        if !actual.is_lock_reference() || !expected.equal(actual) { return self.monitor_mismatch(); }
        // It can be locked again.
        self.replace_all_matches(actual, CellTypeState::make_line_ref(bci as i32));
    }
    fn do_return_monitor_check(&mut self) { if self.monitor_top > 0 { self.monitor_safe = false; } }

    // ── pp* helpers (1:1) ────────────────────────────────────────────────────
    fn ppush1(&mut self, cts: CellTypeState) { self.push(cts); }
    fn ppush(&mut self, ins: &[CellTypeState]) { for &c in ins { self.push(c); } }
    fn ppop1(&mut self, _expect: CellTypeState) { let _ = self.pop(); }
    fn ppop(&mut self, outs: &[CellTypeState]) { for _ in outs { let _ = self.pop(); } }
    fn pp(&mut self, ins: &[CellTypeState], outs: &[CellTypeState]) { self.ppop(ins); self.ppush(outs); }
    fn pp_new_ref(&mut self, ins: &[CellTypeState], bci: usize) {
        self.ppop(ins);
        self.ppush1(CellTypeState::make_line_ref(bci as i32));
    }
    fn ppop_any(&mut self, n: i32) {
        if self.stack_top >= n { self.stack_top -= n; } else { self.verify_error(); }
    }

    /// `ppload`: push the cell-type(s) of local `loc`. For a ref-typed load we
    /// push the variable's actual cell (preserving its line/slot ref identity);
    /// for a value load we push value cells. Simplified from HotSpot's
    /// conflict-splitting (which only affects re-analysis, not oop-ness): if the
    /// loaded local isn't a reference where one was expected we still push a ref
    /// (conservative — keeps the slot an oop).
    fn ppload(&mut self, outs: &[CellTypeState], loc: usize) {
        for (k, &out1) in outs.iter().enumerate() {
            let vcts = self.get_var(loc + k);
            if out1.is_reference() {
                if vcts.is_reference() { self.push(vcts); } else { self.push(out1); }
            } else {
                self.push(out1);
            }
        }
    }
    /// `ppstore`: pop value(s)/ref and store into local(s) starting at `loc`.
    fn ppstore(&mut self, ins: &[CellTypeState], loc: usize) {
        for (k, _expect) in ins.iter().enumerate() {
            let actual = self.pop();
            self.set_var(loc + k, actual);
        }
    }
    /// `ppdupswap`: pop `poplen` cells, push back per the `out` pattern (digits
    /// index 1-based into the popped cells, like HotSpot's "1321" strings).
    fn ppdupswap(&mut self, poplen: usize, out: &str) {
        let mut actual = [CellTypeState::UNINIT; 5];
        for state in &mut actual[..poplen] { *state = self.pop(); }
        for ch in out.bytes() {
            let idx = (ch - b'1') as usize;
            self.push(actual[idx]);
        }
    }

    fn do_astore(&mut self, idx: usize) {
        let r_or_p = self.pop();
        if !r_or_p.is_address() && !r_or_p.is_reference() {
            self.verify_error();
            return;
        }
        self.set_var(idx, r_or_p);
    }
    fn do_ldc(&mut self, idx: u16, bci: usize) {
        if self.cp.ldc_is_reference(idx) {
            self.ppush1(CellTypeState::make_line_ref(bci as i32));
        } else {
            self.ppush1(v());
        }
    }
    fn do_checkcast(&mut self) {
        let actual = self.pop();
        self.push(actual);
    }
    fn do_multianewarray(&mut self, dims: usize, bci: usize) {
        for _ in 0..dims { self.ppop1(v()); }
        self.ppush1(CellTypeState::make_line_ref(bci as i32));
    }

    /// `do_field`: pop receiver (if !static) + value (if put); push value (if get).
    fn do_field(&mut self, is_get: bool, is_static: bool, idx: u16, bci: usize) {
        let desc = self.cp.field_descriptor(idx);
        let eff = sig_field_effect(&desc, bci);
        if is_get {
            // pop receiver if instance, then push field value.
            if !is_static { self.ppop1(r()); }
            self.ppush(&eff);
        } else {
            // putfield/putstatic: pop value, then receiver if instance.
            // HotSpot pops in [value..., receiver] order via the `in` vector.
            // We pop value cells first, then receiver.
            for _ in &eff { let _ = self.pop(); }
            if !is_static { self.ppop1(r()); }
        }
    }

    /// `do_method`: pop args (+ receiver if !static), push return value.
    fn do_method(&mut self, is_static: bool, idx: u16, is_dynamic: bool, bci: usize) {
        let desc = self.cp.method_descriptor(idx, is_dynamic);
        let (args, ret) = sig_method_effect(&desc, bci);
        // Pop args in reverse, then receiver.
        for _ in &args { let _ = self.pop(); }
        if !is_static { let _ = self.pop(); }
        self.ppush(&ret);
    }
}

/// Field descriptor → pushed effect (the value cells a getfield leaves / putfield
/// consumes). 1:1 with `signature_to_effect`.
fn sig_field_effect(desc: &str, bci: usize) -> Vec<CellTypeState> {
    match desc.as_bytes().first() {
        Some(b'L') | Some(b'[') => vec![CellTypeState::make_line_ref(bci as i32)],
        Some(b'J') | Some(b'D') => vec![v(), v()],
        _ => vec![v()],
    }
}

/// Method descriptor → (arg cells, return cells). Args in declaration order
/// (each long/double = 2 value cells, refs = 1 ref cell). Return: void = empty,
/// long/double = vv, ref = a single line-ref at `bci`, else v.
fn sig_method_effect(desc: &str, bci: usize) -> (Vec<CellTypeState>, Vec<CellTypeState>) {
    let bytes = desc.as_bytes();
    let mut args = Vec::new();
    let mut i = 1; // skip '('
    while i < bytes.len() && bytes[i] != b')' {
        match bytes[i] {
            b'L' => {
                while i < bytes.len() && bytes[i] != b';' { i += 1; }
                i += 1;
                args.push(r());
            }
            b'[' => {
                // skip array dims
                while i < bytes.len() && bytes[i] == b'[' { i += 1; }
                if i < bytes.len() && bytes[i] == b'L' {
                    while i < bytes.len() && bytes[i] != b';' { i += 1; }
                }
                i += 1;
                args.push(r());
            }
            b'J' | b'D' => { args.push(v()); args.push(v()); i += 1; }
            _ => { args.push(v()); i += 1; }
        }
    }
    // return type after ')'
    let ret = if i + 1 < bytes.len() {
        match bytes[i + 1] {
            b'V' => vec![],
            b'L' | b'[' => vec![CellTypeState::make_line_ref(bci as i32)],
            b'J' | b'D' => vec![v(), v()],
            _ => vec![v()],
        }
    } else {
        vec![]
    };
    (args, ret)
}

/// Seed the method-entry locals from the signature: `this` (if instance) is a
/// ref in slot 0, then each parameter (long/double take 2 slots). Remaining
/// locals stay uninit. 1:1 with `methodsig_to_effect` + `make_context_uninitialized`.
fn entry_locals(descriptor: &str, is_static: bool, max_locals: usize) -> Vec<CellTypeState> {
    let mut vars = vec![CellTypeState::UNINIT; max_locals];
    let mut slot = 0usize;
    if !is_static {
        vars[slot] = CellTypeState::make_slot_ref(slot); // `this`
        slot += 1;
    }
    let bytes = descriptor.as_bytes();
    let mut i = 1;
    while i < bytes.len() && bytes[i] != b')' {
        match bytes[i] {
            b'L' => { while i < bytes.len() && bytes[i] != b';' { i += 1; } i += 1;
                      if slot < max_locals { vars[slot] = CellTypeState::make_slot_ref(slot); } slot += 1; }
            b'[' => { while i < bytes.len() && bytes[i] == b'[' { i += 1; }
                      if i < bytes.len() && bytes[i] == b'L' { while i < bytes.len() && bytes[i] != b';' { i += 1; } }
                      i += 1; if slot < max_locals { vars[slot] = CellTypeState::make_slot_ref(slot); } slot += 1; }
            b'J' | b'D' => { if slot < max_locals { vars[slot] = v(); }
                             if slot + 1 < max_locals { vars[slot + 1] = v(); } slot += 2; i += 1; }
            _ => { if slot < max_locals { vars[slot] = v(); } slot += 1; i += 1; }
        }
    }
    vars
}

/// Compute the per-block fixpoint analysis for a method. Public entry point.
pub fn analyze<C: CpDescriptors>(
    code: &[u8],
    max_locals: usize,
    max_stack: usize,
    descriptor: &str,
    is_static: bool,
    handler_pcs: &[HandlerPc],
    // Full try-ranges (start_pc, end_pc, handler_pc, is_catch_all) for the
    // exception-edge merge (do_exception_edge). Empty ⇒ method has no handlers.
    exception_ranges: &[(usize, usize, usize, bool)],
    cp: &C,
) -> OopMapForMethod {
    let mut blocks = build_basic_blocks(code, handler_pcs);
    // An upper bound for the monitors that a method holds if it leaves them in order.
    let instructions = || bytecodes::instruction_starts(code).into_iter().map(|bci| bytecodes::java_code(code[bci]));
    let max_monitors = instructions().filter(|&c| c == 194).count();
    let returns = bytecodes::subroutine_returns(code);
    // jsr and monitors aren't in the same method since long.
    let mut monitor_safe = !instructions().any(|c| matches!(c, 168 | 201));
    let state_len = max_locals + max_stack + max_monitors;
    for b in blocks.iter_mut() {
        b.state = vec![CellTypeState::BOTTOM; state_len];
    }

    // Entry state into block 0.
    let entry = entry_locals(descriptor, is_static, max_locals);
    if let Some(b0) = blocks.first_mut() {
        b0.state[..max_locals].copy_from_slice(&entry[..max_locals]);
        b0.stack_top = 0;
        b0.monitor_top = 0;
        b0.changed = true;
    }
    // NOTE: handler blocks are intentionally NOT pre-seeded with entry locals.
    // (`handler_pcs` is consumed above by build_basic_blocks to make each handler
    // a block header.) HotSpot fills a handler's entry state solely via
    // `do_exception_edge` — the live locals at each covered, trappable bci + one
    // exception ref on the stack. Pre-seeding with method-entry (UNINIT) locals
    // would merge UNINIT into those live locals and downgrade them to non-refs,
    // dropping exactly the roots this analysis must find.

    // Fixpoint.
    let mut change = true;
    let mut guard = 0;
    while change {
        change = false;
        guard += 1;
        if guard > 100_000 { monitor_safe = false; break; } // safety
        for bi in 0..blocks.len() {
            if !blocks[bi].changed { continue; }
            blocks[bi].changed = false;
            change = true;
            monitor_safe &= interp_bb(code, &mut blocks, bi, [max_locals, max_stack, max_monitors], exception_ranges, &returns, cp);
        }
    }

    OopMapForMethod { blocks, max_locals, max_stack, max_monitors, monitor_safe }
}

/// Interpret one basic block, then merge its exit state into successors. Whether no
/// monitor mismatch was found.
fn interp_bb<C: CpDescriptors>(
    code: &[u8], blocks: &mut [BasicBlock], bi: usize,
    [max_locals, max_stack, max_monitors]: [usize; 3],
    exception_ranges: &[(usize, usize, usize, bool)], returns: &[(usize, usize)], cp: &C,
) -> bool {
    let bb_bci = blocks[bi].bci;
    let bb_end = blocks[bi].end_bci;
    let next_block_bci = blocks.get(bi + 1).map(|b| b.bci).unwrap_or(code.len());

    let mut interp = Interp {
        code, max_locals, max_stack, max_monitors, cp,
        state: blocks[bi].state.clone(),
        stack_top: blocks[bi].stack_top,
        monitor_top: blocks[bi].monitor_top,
        monitor_safe: true,
        got_error: false,
    };

    // Interpret each instruction in [bb_bci, next_block_bci).
    let mut bci = bb_bci;
    while bci < next_block_bci {
        let len = instruction_length_at(code, bci);
        if len <= 0 { interp.got_error = true; break; }
        let len = len as usize;
        let is_last = bci == bb_end;

        // EXCEPTION EDGE (do_exception_edge): BEFORE interpreting a trappable
        // bytecode, merge the CURRENT locals (the state on entry to this bci,
        // i.e. what's live if it throws) into every covering handler block, with
        // a single ref (the exception) on the operand stack. HotSpot runs this at
        // the top of each covered instruction; doing it pre-interp matches that —
        // the throw happens at the instruction, so the locals it sees are the
        // pre-instruction ones. Without this, a local first stored inside a
        // try-block never reaches the handler's oop map (and the handler's
        // downstream join drops it) → missed root → moving-GC wild-ref crash.
        if !exception_ranges.is_empty() || interp.monitor_top != 0 {
            do_exception_edge(code, blocks, &mut interp, bci, exception_ranges);
        }

        let had_monitors = interp.monitor_top != BAD_MONITORS;
        interp.interp1(bci);
        if had_monitors && interp.monitor_top == BAD_MONITORS && bytecodes::java_code(code[bci]) == 195 {
            // do_monitorexit: visit it again, it can throw.
            blocks[bi].changed = true;
            blocks[bi].monitor_top = BAD_MONITORS;
        }
        if interp.got_error {
            #[cfg(test)]
            GOT_ERROR_OPCODES.with(|h| { *h.borrow_mut().entry(bytecodes::java_code(code[bci])).or_insert(0usize) += 1; });
            return false;
        }

        if is_last {
            // Control-flow transfer to targets + fall-through.
            let flow = bytecodes::jump_targets(code, bci, len);
            for &t in &flow.targets {
                merge_into(blocks, &mut interp, t);
            }
            if flow.fell_through {
                merge_into(blocks, &mut interp, next_block_bci);
            }
            // ret_jump_targets_do
            if let Some(variable) = bytecodes::ret_variable(code, bci) {
                let address = interp.state[variable];
                if !address.is_good_address() { return false; }
                for &(_, next) in returns.iter().filter(|(start, _)| *start == address.get_info() as usize) { merge_into(blocks, &mut interp, next); }
            }
        }
        bci += len;
    }
    interp.monitor_safe && !interp.got_error
}

/// Merge `interp`'s current state into the block starting at `bci`.
/// 1:1 with `merge_state_into_bb`.
fn merge_into(blocks: &mut [BasicBlock], interp: &mut Interp<impl CpDescriptors>, bci: usize) {
    let bb = match block_containing(blocks, bci) {
        Some(i) if blocks[i].bci == bci => &mut blocks[i],
        _ => return, // target not a block header (shouldn't happen for valid code)
    };
    let values = 0..interp.max_locals + interp.stack_top.max(0) as usize;
    if interp.stack_top == bb.stack_top {
        // Merge local+stack vectors, even if the monitors don't match.
        merge_cells(bb, &interp.state, values);
        if interp.monitor_top == bb.monitor_top {
            merge_cells(bb, &interp.state, interp.monitors());
        } else {
            // From here on nothing is known of them, and `monitorexit` can throw.
            if bb.monitor_top != BAD_MONITORS { bb.changed = true; }
            bb.monitor_top = BAD_MONITORS;
            interp.monitor_safe = false;
        }
    } else if !bb.is_reachable() {
        // First visit: copy_state.
        for i in values {
            let cell = interp.state[i];
            bb.state[i] = if cell.is_nonlock_reference() { CellTypeState::make_slot_ref(i) } else { cell };
        }
        for i in interp.monitors() { bb.state[i] = interp.state[i]; }
        bb.stack_top = interp.stack_top;
        bb.monitor_top = interp.monitor_top;
        bb.changed = true;
    }
    // else: stack-height conflict — verifier would have rejected; ignore.
}

fn merge_cells(bb: &mut BasicBlock, state: &[CellTypeState], cells: std::ops::Range<usize>) {
    for i in cells {
        let (from, to) = (state[i], bb.state[i]);
        let merged = if to.is_bottom() { from } else if from.is_bottom() { to } else { from.merge(to, i) };
        if !merged.equal(to) { bb.changed = true; bb.state[i] = merged; }
    }
}

/// `do_exception_edge`: at a trappable bytecode inside one or more try-ranges,
/// merge the CURRENT locals into each covering handler block, with the operand
/// stack reset to a single reference (the thrown exception). 1:1 with HotSpot
/// `GenerateOopMap::do_exception_edge`: skip non-trapping bytecodes and the
/// `aload_0` rewrite-trap special case; scan handlers in table order, stopping
/// at the first catch-all.
fn do_exception_edge(
    code: &[u8], blocks: &mut [BasicBlock],
    interp: &mut Interp<impl CpDescriptors>, bci: usize,
    exception_ranges: &[(usize, usize, usize, bool)],
) {
    let c = bytecodes::java_code(code[bci]);
    if !bytecodes::can_trap(c) { return; }
    match c {
        // aload_0 only "traps" for HotSpot's interpreter rewriting; the monitor
        // analysis assumes it does not throw, so no exception edge (1:1).
        42 => return,
        // A method that is left with monitors throws.
        172..=177 if interp.monitor_top == 0 => return,
        // Of a monitor that is held.
        195 if interp.monitor_top > 0 => return,
        _ => {}
    }

    // Temporarily what the handler starts with: one exception ref on the stack.
    let bottom = interp.max_locals;
    if interp.max_stack > 0 {
        let (first, stack_top) = (interp.state[bottom], interp.stack_top);
        (interp.state[bottom], interp.stack_top) = (CellTypeState::make_slot_ref(bottom), 1);
        let mut is_caught = false;
        for &(start, end, handler, is_catch_all) in exception_ranges {
            if start <= bci && bci < end {
                merge_into(blocks, interp, handler);
                if is_catch_all { is_caught = true; break; }
            }
        }
        (interp.state[bottom], interp.stack_top) = (first, stack_top);
        if is_caught { return; }
    }
    // It can leave the method.
    if interp.monitor_top != 0 { interp.monitor_safe = false; }
}

impl<'a, C: CpDescriptors> Interp<'a, C> {
    /// 1:1 with `interp1`: the per-opcode cell-state transfer.
    fn interp1(&mut self, bci: usize) {
        let c = bytecodes::java_code(self.code[bci]);
        match c {
            0 | 167 | 200 | 132 => {}                 // nop, goto, goto_w, iinc
            177 => self.do_return_monitor_check(),     // return
            1 | 187 => self.ppush1(CellTypeState::make_line_ref(bci as i32)), // aconst_null, new
            2..=8 | 11..=13 | 16 | 17 => self.ppush1(v()), // iconst*/fconst*/bipush/sipush
            9 | 10 | 14 | 15 => self.ppush(&[v(), v()]),    // lconst*/dconst*
            20 => self.ppush(&[v(), v()]),             // ldc2_w
            18 | 19 => self.do_ldc(self.ldc_index(bci, c), bci), // ldc, ldc_w
            // iload/fload + typed variants
            21 | 23 => self.ppload(&[v()], self.local_index(bci, c)),
            22 | 24 => self.ppload(&[v(), v()], self.local_index(bci, c)), // lload, dload
            25 => self.ppload(&[r()], self.local_index(bci, c)),           // aload
            26..=29 => self.ppload(&[v()], (c - 26) as usize),            // iload_0..3
            34..=37 => self.ppload(&[v()], (c - 34) as usize),            // fload_0..3
            30..=33 => self.ppload(&[v(), v()], (c - 30) as usize),       // lload_0..3
            38..=41 => self.ppload(&[v(), v()], (c - 38) as usize),       // dload_0..3
            42..=45 => self.ppload(&[r()], (c - 42) as usize),           // aload_0..3
            // array loads
            46 | 48 | 51 | 52 | 53 => self.pp(&[v(), r()], &[v()]), // iaload/faload/baload/caload/saload
            47 | 49 => self.pp(&[v(), r()], &[v(), v()]),           // laload, daload
            50 => self.pp_new_ref(&[v(), r()], bci),                // aaload
            // stores
            54 | 56 => self.ppstore(&[v()], self.local_index(bci, c)),       // istore, fstore
            55 | 57 => self.ppstore(&[v(), v()], self.local_index(bci, c)),  // lstore, dstore
            58 => self.do_astore(self.local_index(bci, c)),                  // astore
            59..=62 => self.ppstore(&[v()], (c - 59) as usize),             // istore_0..3
            67..=70 => self.ppstore(&[v()], (c - 67) as usize),             // fstore_0..3
            63..=66 => self.ppstore(&[v(), v()], (c - 63) as usize),        // lstore_0..3
            71..=74 => self.ppstore(&[v(), v()], (c - 71) as usize),        // dstore_0..3
            75..=78 => self.do_astore((c - 75) as usize),                   // astore_0..3
            // array stores
            79 | 81 | 84 | 85 | 86 => self.ppop(&[v(), v(), r()]), // iastore/fastore/bastore/castore/sastore
            80 | 82 => self.ppop(&[v(), v(), v(), r()]),           // lastore, dastore
            83 => self.ppop(&[r(), v(), r()]),                     // aastore
            87 => self.ppop_any(1),                                // pop
            88 => self.ppop_any(2),                                // pop2
            89 => self.ppdupswap(1, "11"),                         // dup
            90 => self.ppdupswap(2, "121"),                        // dup_x1
            91 => self.ppdupswap(3, "1321"),                       // dup_x2
            92 => self.ppdupswap(2, "2121"),                       // dup2
            93 => self.ppdupswap(3, "21321"),                      // dup2_x1
            94 => self.ppdupswap(4, "214321"),                     // dup2_x2
            95 => self.ppdupswap(2, "12"),                         // swap
            // int/float category-1 binops (vv->v): iadd..ixor. One range guarded
            // by is_int_binop — the previous hand-split ranges (120..=123 |
            // 126..=131) silently EXCLUDED 124 (iushr), which fell through to
            // verify_error and killed reachability for every method using it
            // (found by the StackMapTable verifier sweep). is_int_binop is the
            // single source of truth for which opcodes take vv->v.
            96..=131 if is_int_binop(c) => self.pp(&[v(), v()], &[v()]),
            _ => self.interp1_rest(bci, c),
        }
    }

    /// The remaining opcodes (arithmetic widening, branches, fields, invokes,
    /// arrays, etc.). Split out to keep the hot match readable.
    fn interp1_rest(&mut self, bci: usize, c: u8) {
        match c {
            // long/double binops: vvvv -> vv. ladd/lsub/lmul/ldiv (97/101/105/
            // 109), dadd/dsub/dmul/ddiv (99/103/107/111), land/lor/lxor (127/129/
            // 131), AND lrem/drem (113/115) — the last two were omitted, killing
            // block reachability for every method doing long/double remainder
            // (found by the StackMapTable verifier sweep).
            97 | 99 | 101 | 103 | 105 | 107 | 109 | 111 | 113 | 115 | 127 | 129 | 131
                => self.pp(&[v(), v(), v(), v()], &[v(), v()]),
            // ineg/fneg + i2f/f2i/i2b/i2c/i2s: v -> v (JVMS Table 6.5 conversions
            // that stay category-1). 134 i2f, 139 f2i, 145 i2b, 146 i2c, 147 i2s.
            116 | 118 | 134 | 139 | 145 | 146 | 147 => self.pp(&[v()], &[v()]),
            // lneg/dneg + l2d/d2l: vv -> vv (both operand and result category-2).
            // 138 l2d, 143 d2l.
            117 | 119 | 138 | 143 => self.pp(&[v(), v()], &[v(), v()]),
            // lshl/lshr/lushr: vvv -> vv (long value + int shift-amount -> long).
            121 | 123 | 125 => self.pp(&[v(), v(), v()], &[v(), v()]),
            // widening from category-1 to category-2: v -> vv.
            // 133 i2l, 135 i2d, 140 f2l, 141 f2d.
            133 | 135 | 140 | 141 => self.pp(&[v()], &[v(), v()]),
            // narrowing from category-2 to category-1: vv -> v.
            // 136 l2i, 137 l2f, 142 d2i, 144 d2f.
            136 | 137 | 142 | 144 => self.pp(&[v(), v()], &[v()]),
            // lcmp/dcmpl/dcmpg: vvvv -> v
            148 | 151 | 152 => self.pp(&[v(), v(), v(), v()], &[v()]),
            // fcmpl/fcmpg: vv -> v
            149 | 150 => self.pp(&[v(), v()], &[v()]),
            // if<cond> / tableswitch / lookupswitch: pop one value
            153..=158 | 170 | 171 => self.ppop1(v()),
            // ireturn/freturn: pop value
            172 | 174 => { self.do_return_monitor_check(); self.ppop1(v()) }
            // if_icmp<cond>: pop two values
            159..=164 => self.ppop(&[v(), v()]),
            // lreturn/dreturn: pop vv
            173 | 175 => { self.do_return_monitor_check(); self.ppop(&[v(), v()]) }
            // if_acmp<cond>: pop two refs
            165 | 166 => self.ppop(&[r(), r()]),
            168 | 201 => self.do_jsr(bci),                    // jsr, jsr_w
            169 => {}                                          // ret
            178 => self.do_field(true, true, self.cp_index(bci), bci),   // getstatic
            179 => self.do_field(false, true, self.cp_index(bci), bci),  // putstatic
            180 => self.do_field(true, false, self.cp_index(bci), bci),  // getfield
            181 => self.do_field(false, false, self.cp_index(bci), bci), // putfield
            182 | 183 => self.do_method(false, self.cp_index(bci), false, bci), // invokevirtual/special
            184 => self.do_method(true, self.cp_index(bci), false, bci),  // invokestatic
            185 => self.do_method(false, self.cp_index(bci), false, bci), // invokeinterface
            186 => self.do_method(true, self.cp_index(bci), true, bci),   // invokedynamic
            188 | 189 => self.pp_new_ref(&[v()], bci),         // newarray, anewarray
            192 => self.do_checkcast(),                        // checkcast
            190 | 193 => self.pp(&[r()], &[v()]),              // arraylength, instanceof
            194 => self.do_monitorenter(bci),
            195 => self.do_monitorexit(bci),
            191 => {}                                          // athrow
            176 => { self.do_return_monitor_check(); self.ppop1(r()) } // areturn
            198 | 199 => self.ppop1(r()),                      // ifnull, ifnonnull
            197 => self.do_multianewarray(self.code[bci + 3] as usize, bci), // multianewarray
            196 => self.interp_wide(bci),                      // wide
            _ => self.verify_error(),
        }
    }

    /// The address stands for the start of the subroutine.
    fn do_jsr(&mut self, bci: usize) {
        let target = bytecodes::jump_targets(self.code, bci, 0).targets[0];
        self.push(CellTypeState::make_addr(target as i32));
    }

    /// `wide` prefix: the following opcode with a u2 local index.
    fn interp_wide(&mut self, bci: usize) {
        let op = self.code[bci + 1];
        let idx = ((self.code[bci + 2] as usize) << 8) | self.code[bci + 3] as usize;
        match op {
            21 | 23 => self.ppload(&[v()], idx),       // iload/fload
            22 | 24 => self.ppload(&[v(), v()], idx),  // lload/dload
            25 => self.ppload(&[r()], idx),            // aload
            54 | 56 => self.ppstore(&[v()], idx),      // istore/fstore
            55 | 57 => self.ppstore(&[v(), v()], idx), // lstore/dstore
            58 => self.do_astore(idx),                 // astore
            132 => {}                                  // iinc
            169 => {}                                  // ret
            _ => self.verify_error(),
        }
    }

    // operand decoders
    fn local_index(&self, bci: usize, _c: u8) -> usize { self.code[bci + 1] as usize }
    fn cp_index(&self, bci: usize) -> u16 { ((self.code[bci + 1] as u16) << 8) | self.code[bci + 2] as u16 }
    fn ldc_index(&self, bci: usize, c: u8) -> u16 {
        if c == 18 { self.code[bci + 1] as u16 } else { self.cp_index(bci) }
    }
}

fn is_int_binop(c: u8) -> bool {
    // int/float binary ops that take vv->v (excludes long/double, which are
    // vvvv->vv and handled in interp1_rest). The odd opcodes in the gaps are the
    // long/double variants (97 ladd, 99 dadd, …, 121 lshl, 123 lshr, 125 lushr).
    matches!(c,
        96 | 98 | 100 | 102 | 104 | 106 | 108 | 110 | // iadd fadd isub fsub imul fmul idiv fdiv
        112 | 114 |                                    // irem frem
        120 | 122 | 124 | 126 | 128 | 130              // ishl ishr iushr iand ior ixor
    )
}

impl OopMapForMethod {
    /// The bci of the instruction a suspended frame is executing. Its `pc` has
    /// moved past that instruction (or into its operands), where HotSpot's bcp
    /// still points at it.
    pub fn executing_bci(&self, code: &[u8], pc: usize) -> usize {
        let Some(last) = pc.checked_sub(1) else { return 0 };
        let Some(bi) = block_containing(&self.blocks, last) else { return pc };
        let mut at = self.blocks[bi].bci;
        loop {
            let len = instruction_length_at(code, at);
            if len <= 0 || at + len as usize > last { return at; }
            at += len as usize;
        }
    }

    /// Compute the precise reference oop map at `bci`: replay the containing
    /// block's entry state up to (not including) `bci`, then read which locals
    /// and stack slots are references. This is what the GC consults for a frame
    /// stopped at `bci`.
    pub fn oop_map_at<C: CpDescriptors>(&self, code: &[u8], bci: usize, cp: &C) -> Option<OopMapAtBci> {
        let interp = self.replay(code, bci, cp)?;
        // Read references off the state.
        let mut local_refs = Vec::new();
        for i in 0..self.max_locals {
            if interp.state[i].is_reference() { local_refs.push(i); }
        }
        let mut stack_refs = Vec::new();
        for i in 0..interp.stack_top.max(0) as usize {
            if interp.state[self.max_locals + i].is_reference() { stack_refs.push(i); }
        }
        Some(OopMapAtBci { local_refs, stack_refs, stack_height: interp.stack_top.max(0) as usize })
    }

    /// The monitors that are held at `bci`, the first one first: the locals that have
    /// each of them.
    pub fn monitors_at<C: CpDescriptors>(&self, code: &[u8], bci: usize, cp: &C) -> Option<Vec<Vec<usize>>> {
        let interp = self.replay(code, bci, cp)?;
        if interp.monitor_top == BAD_MONITORS { return None; }
        let locals_with = |cell: CellTypeState| (0..self.max_locals).filter(|&i| interp.state[i].equal(cell)).collect();
        Some(interp.monitors().map(|m| locals_with(interp.state[m])).collect())
    }

    /// The state before the instruction at `bci`.
    fn replay<'a, C: CpDescriptors>(&self, code: &'a [u8], bci: usize, cp: &'a C) -> Option<Interp<'a, C>> {
        let bi = block_containing(&self.blocks, bci)?;
        if !self.blocks[bi].is_reachable() { return None; }
        let mut interp = Interp {
            code, max_locals: self.max_locals, max_stack: self.max_stack, max_monitors: self.max_monitors, cp,
            state: self.blocks[bi].state.clone(),
            stack_top: self.blocks[bi].stack_top,
            monitor_top: self.blocks[bi].monitor_top,
            monitor_safe: true,
            got_error: false,
        };
        let mut at = self.blocks[bi].bci;
        while at < bci {
            let len = instruction_length_at(code, at);
            if len <= 0 { return None; }
            interp.interp1(at);
            at += len as usize;
        }
        Some(interp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal CP stub: maps a few indices to descriptors for tests.
    struct StubCp;
    impl CpDescriptors for StubCp {
        fn field_descriptor(&self, idx: u16) -> String {
            match idx { 1 => "I".into(), 2 => "Ljava/lang/Object;".into(), _ => "I".into() }
        }
        fn method_descriptor(&self, idx: u16, _dyn: bool) -> String {
            match idx {
                10 => "()V".into(),
                11 => "(I)Ljava/lang/String;".into(),
                12 => "(Ljava/lang/Object;)V".into(),
                _ => "()V".into(),
            }
        }
        fn ldc_is_reference(&self, idx: u16) -> bool { idx == 99 }
    }

    #[test]
    fn test_simple_aload_areturn() {
        // static Object id(Object o) { return o; }
        //   0: aload_0   1: areturn
        let code = [42u8, 176];
        let m = analyze(&code, 1, 1, "(Ljava/lang/Object;)Ljava/lang/Object;", true, &[], &[], &StubCp);
        // At bci 0 (entry): local 0 is a ref (the param), stack empty.
        let at0 = m.oop_map_at(&code, 0, &StubCp).unwrap();
        assert_eq!(at0.local_refs, vec![0]);
        assert_eq!(at0.stack_refs, Vec::<usize>::new());
        // At bci 1 (after aload_0): local 0 ref, stack[0] ref.
        let at1 = m.oop_map_at(&code, 1, &StubCp).unwrap();
        assert_eq!(at1.local_refs, vec![0]);
        assert_eq!(at1.stack_refs, vec![0]);
        assert_eq!(at1.stack_height, 1);
    }

    #[test]
    fn test_executing_bci() {
        //   0: aload_0   1: invokestatic #10   4: areturn
        let code = [42u8, 184, 0, 10, 176];
        let m = analyze(&code, 1, 1, "(Ljava/lang/Object;)Ljava/lang/Object;", true, &[], &[], &StubCp);
        for (pc, bci) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 1), (5, 4)] {
            assert_eq!(m.executing_bci(&code, pc), bci, "pc {pc}");
        }
        // The argument of a call being resolved is still on the stack there.
        assert_eq!(m.oop_map_at(&code, 1, &StubCp).unwrap().stack_refs, vec![0]);
    }

    #[test]
    fn test_primitive_local_not_a_ref() {
        // static int add(int a, int b) { return a + b; }
        //   0: iload_0  1: iload_1  2: iadd  3: ireturn
        let code = [26u8, 27, 96, 172];
        let m = analyze(&code, 2, 2, "(II)I", true, &[], &[], &StubCp);
        let at0 = m.oop_map_at(&code, 0, &StubCp).unwrap();
        assert!(at0.local_refs.is_empty(), "int params are not refs");
        // after both iloads: stack height 2, no refs.
        let at2 = m.oop_map_at(&code, 2, &StubCp).unwrap();
        assert_eq!(at2.stack_height, 2);
        assert!(at2.stack_refs.is_empty());
    }

    #[test]
    fn test_ctor_this_is_ref_at_return() {
        // Exactly AtomicInteger.<init>(I)V:
        //   0: aload_0            (42)
        //   1: invokespecial #1   (183 0 1)  Number.<init>()V
        //   4: aload_0            (42)
        //   5: iload_1            (27)
        //   6: putfield #7        (181 0 7)  value:I
        //   9: return             (177)
        // `this` (local 0) MUST be a reference at EVERY bci incl. pc=9 (return) —
        // a moving GC firing anywhere in a ctor must find+update the receiver.
        let code = [42u8, 183, 0, 1, 42, 27, 181, 0, 7, 177];
        let m = analyze(&code, 4, 2, "(I)V", false, &[], &[], &StubCp);
        for &pc in &[0usize, 4, 5, 6, 9] {
            let at = m.oop_map_at(&code, pc, &StubCp)
                .unwrap_or_else(|| panic!("no map at pc={pc}"));
            assert!(at.local_refs.contains(&0),
                "ctor `this` (local 0) must be a ref at pc={pc}, got local_refs={:?}", at.local_refs);
        }
    }

    /// Which local has the monitor, and what makes a method unsafe: a lock that stays, one that
    /// isn't there, and two of the same object.
    #[test]
    fn test_monitor_pairs() {
        let analyzed = |code: &[u8]| analyze(code, 2, 2, "()V", false, &[], &[], &StubCp);
        // aload_0; dup; astore_1; monitorenter; aload_1; monitorexit; return
        let paired = [42, 89, 76, 194, 43, 195, 177];
        let m = analyzed(&paired);
        assert!(m.monitor_safe);
        assert_eq!(m.monitors_at(&paired, 4, &StubCp), Some(vec![vec![0, 1]]));
        assert_eq!(m.monitors_at(&paired, 6, &StubCp), Some(vec![]));
        assert!(!analyzed(&[42, 194, 177]).monitor_safe);
        assert!(!analyzed(&[42, 195, 177]).monitor_safe);
        assert!(!analyzed(&[42, 194, 42, 194, 42, 195, 42, 195, 177]).monitor_safe);
    }

    #[test]
    fn test_new_pushes_ref() {
        // new #x; dup; ... — `new` pushes a ref.
        //   0: new (187) idx; 3: areturn(176)
        let code = [187u8, 0, 5, 176];
        let m = analyze(&code, 1, 2, "()Ljava/lang/Object;", true, &[], &[], &StubCp);
        let at3 = m.oop_map_at(&code, 3, &StubCp).unwrap();
        assert_eq!(at3.stack_refs, vec![0], "new leaves a ref on the stack");
    }

    #[test]
    fn test_getfield_ref_vs_int() {
        // aload_0; getfield I (idx1) -> int on stack (no ref)
        //   0: aload_0(42)  1: getfield(180) idx=1  4: ireturn(172)
        let code = [42u8, 180, 0, 1, 172];
        let m = analyze(&code, 1, 1, "(Lx;)I", false, &[], &[], &StubCp);
        let at4 = m.oop_map_at(&code, 4, &StubCp).unwrap();
        assert!(at4.stack_refs.is_empty(), "getfield I leaves an int");
        // aload_0; getfield Object (idx2) -> ref on stack
        //   0: aload_0  1: getfield idx=2  4: areturn(176)
        let code = [42u8, 180, 0, 2, 176];
        let m = analyze(&code, 1, 1, "(Lx;)Ljava/lang/Object;", false, &[], &[], &StubCp);
        let at4 = m.oop_map_at(&code, 4, &StubCp).unwrap();
        assert_eq!(at4.stack_refs, vec![0], "getfield Object leaves a ref");
    }

    #[test]
    fn test_invoke_pops_args_pushes_ret() {
        // static String f() { return g(5); }  where g = (I)Ljava/lang/String;
        //   0: iconst_5(8)  1: invokestatic(184) idx=11  4: areturn(176)
        let code = [8u8, 184, 0, 11, 176];
        let m = analyze(&code, 0, 2, "()Ljava/lang/String;", true, &[], &[], &StubCp);
        let at1 = m.oop_map_at(&code, 1, &StubCp).unwrap();
        assert_eq!(at1.stack_height, 1); // the int arg
        assert!(at1.stack_refs.is_empty());
        let at4 = m.oop_map_at(&code, 4, &StubCp).unwrap();
        assert_eq!(at4.stack_refs, vec![0], "invoke return ref on stack");
        assert_eq!(at4.stack_height, 1);
    }

    #[test]
    fn test_loop_with_ref_local() {
        // Object loop holding a ref local across a back-edge:
        //   static Object f(Object o) {
        //     for (int i=0;i<10;i++) {}
        //     return o;
        //   }
        // locals: 0=o(ref), 1=i(int). The merge at the loop header must keep
        // local 0 a reference on every iteration.
        //   0: iconst_0     1: istore_1
        //   2: iload_1      3: bipush 10   5: if_icmpge 14
        //   8: iinc 1,1     11: goto 2
        //   14: aload_0     15: areturn
        let code = [3u8, 60, 27, 16, 10, 162, 0, 9, 132, 1, 1, 167, 0xFF, 0xF7, 42, 176];
        let m = analyze(&code, 2, 2, "(Ljava/lang/Object;)Ljava/lang/Object;", true, &[], &[], &StubCp);
        // At the loop header (bci 2) local 0 must be a ref.
        let at2 = m.oop_map_at(&code, 2, &StubCp).unwrap();
        assert!(at2.local_refs.contains(&0), "ref local survives the loop merge");
        // At areturn, the ref is loaded onto the stack.
        let at15 = m.oop_map_at(&code, 15, &StubCp).unwrap();
        assert_eq!(at15.stack_refs, vec![0]);
        assert!(at15.local_refs.contains(&0));
    }
}
