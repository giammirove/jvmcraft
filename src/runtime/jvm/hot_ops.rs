#![allow(dead_code)]

use crate::runtime::{frame::Frame, types::Slot};
use crate::utils::ju4;

// Hot-path opcodes as free functions.
// No &mut self, no Result, no frames.last_mut().unwrap(), no arena.buf_mut().
// The dispatch loop caches frame_ptr and arena_ptr and passes them directly.

// ─── Operand-stack pointer ───────────────────────────────────────────────────
// `Sp` is the operand-stack top held as a raw slot pointer, like HotSpot's
// template interpreter keeping the expression-stack pointer in a register
// (rsp / Rstack). An index `sp` needed `arena_ptr + sp*8` on every access, which
// kept `arena_ptr` live across the whole dispatch loop; on x86-64 that value was
// spilled and reloaded per opcode. The FrameArena is fixed-capacity and never
// reallocates (arena.rs), so a pointer into it is stable for the thread's life.
// `frame.stack_top` stays an arena index; convert only at the sync/reload
// boundaries with `Sp::at` / `Sp::index`.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(transparent)]
pub(crate) struct Sp(pub(crate) *mut Slot);

impl Sp {
    /// The stack pointer for arena index `idx`.
    #[inline(always)]
    pub(crate) fn at(base: *mut Slot, idx: usize) -> Sp { Sp(base.wrapping_add(idx)) }
    /// This pointer as an arena index (for frame.stack_top).
    #[inline(always)]
    pub(crate) fn index(self, base: *mut Slot) -> usize {
        (self.0 as usize - base as usize) / std::mem::size_of::<Slot>()
    }
    #[inline(always)]
    pub(crate) fn ptr(self) -> *mut Slot { self.0 }
}

impl std::ops::Add<usize> for Sp {
    type Output = Sp;
    #[inline(always)]
    fn add(self, n: usize) -> Sp { Sp(self.0.wrapping_add(n)) }
}
impl std::ops::Sub<usize> for Sp {
    type Output = Sp;
    #[inline(always)]
    fn sub(self, n: usize) -> Sp { Sp(self.0.wrapping_sub(n)) }
}
impl std::ops::AddAssign<usize> for Sp {
    #[inline(always)]
    fn add_assign(&mut self, n: usize) { self.0 = self.0.wrapping_add(n); }
}
impl std::ops::SubAssign<usize> for Sp {
    #[inline(always)]
    fn sub_assign(&mut self, n: usize) { self.0 = self.0.wrapping_sub(n); }
}

/// An arena address: a `usize` is an index from the arena base (locals,
/// frame.stack_top), an `Sp` is already absolute and ignores the base.
pub(crate) trait ArenaIndex: Copy {
    unsafe fn slot_ptr(self, base: *mut Slot) -> *mut Slot;
}
impl ArenaIndex for usize {
    #[inline(always)]
    unsafe fn slot_ptr(self, base: *mut Slot) -> *mut Slot { base.add(self) }
}
impl ArenaIndex for Sp {
    #[inline(always)]
    unsafe fn slot_ptr(self, _base: *mut Slot) -> *mut Slot { self.0 }
}

// Arena access: range-checked in debug, unchecked in release.
#[inline(always)]
unsafe fn arena_slot<I: ArenaIndex>(ptr: *mut Slot, idx: I) -> *mut Slot {
    let p = idx.slot_ptr(ptr);
    debug_assert!(
        (p as usize).wrapping_sub(ptr as usize) < (1usize << 20) * std::mem::size_of::<Slot>(),
        "arena access outside the 1M-slot arena"
    );
    p
}

#[inline(always)]
unsafe fn arena_read<I: ArenaIndex>(ptr: *mut Slot, idx: I) -> Slot {
    *arena_slot(ptr, idx)
}

#[inline(always)]
unsafe fn arena_write<I: ArenaIndex>(ptr: *mut Slot, idx: I, val: Slot) {
    *arena_slot(ptr, idx) = val;
}

#[inline(always)]
pub(crate) unsafe fn arena_read_ref<I: ArenaIndex>(ptr: *mut Slot, idx: I) -> ju4 {
    arena_read(ptr, idx).as_ref()
}

#[inline(always)]
pub(crate) unsafe fn arena_read_int<I: ArenaIndex>(ptr: *mut Slot, idx: I) -> i32 {
    arena_read(ptr, idx).as_int()
}

#[inline(always)]
pub(crate) unsafe fn arena_read_slot<I: ArenaIndex>(ptr: *mut Slot, idx: I) -> Slot {
    arena_read(ptr, idx)
}

#[inline(always)]
pub(crate) unsafe fn arena_write_slot<I: ArenaIndex>(ptr: *mut Slot, idx: I, val: Slot) {
    arena_write(ptr, idx, val);
}

// ─── Cat2 helpers (like HotSpot: write value to lower slot, bump sp by 2) ────
// Long/Double occupy 2 stack slots per JVM spec but only the lower slot holds
// the value. The upper slot is dead padding (never read independently).

/// Push cat-2 `val` at `sp` (lower slot), return `sp+2`.
#[inline(always)]
fn push_cat2(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, val: Slot) -> Sp {
    debug_assert!(sp.index(arena_ptr) + 1 < frame.stack_end,
        "stack overflow (cat2) in {}.{}: sp={} stack_end={}",
        frame.get_classname(), frame.get_method_name(), sp.index(arena_ptr), frame.stack_end);
    unsafe { arena_write(arena_ptr, sp, val); }
    sp + 2
}

/// Read cat-2 value at `sp-2`, without changing sp.
#[inline(always)]
fn peek_cat2(arena_ptr: *mut Slot, sp: Sp) -> Slot {
    unsafe { arena_read(arena_ptr, sp - 2) }
}

// ─── Stack helpers (cat1) ────────────────────────────────────────────────────
// Like HotSpot's SET_STACK_SLOT / STACK_SLOT macros.
// All inline to zero cost — just readable wrappers over raw pointer arithmetic.

// ─── SP-PIN: register-resident operand-stack-top primitives ─────────────────
// The operand-stack top (`sp`) is threaded by VALUE through every hot helper:
// taken as a `usize` arg, returned as the new `usize`. `frame` is passed only
// as `&Frame` for the frame-invariant bases (local_start / stack_end) — the
// helpers NEVER read or write `frame.stack_top`. The dispatch loop owns the
// canonical `sp` in a register and spills it to `frame.stack_top` only at cold/
// suspension boundaries (sync_sp!). This removes the per-opcode memory
// round-trip of frame.stack_top (proven ~3.2x on the stack-op micro-bench);
// matches HotSpot's template interpreter keeping the stack pointer in a reg.

/// Push `val` at `sp`, return `sp+1`.
#[inline(always)]
pub(crate) fn push(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, val: Slot) -> Sp {
    debug_assert!(sp.index(arena_ptr) < frame.stack_end,
        "stack overflow in {}.{}: sp={} stack_end={}",
        frame.get_classname(), frame.get_method_name(), sp.index(arena_ptr), frame.stack_end);
    unsafe { arena_write(arena_ptr, sp, val); }
    sp + 1
}

/// Read slot at `sp-1` (top) without changing sp.
#[inline(always)]
fn peek(arena_ptr: *mut Slot, sp: Sp) -> Slot {
    unsafe { arena_read(arena_ptr, sp - 1) }
}

/// Read slot at `depth` below top (0 = top), without changing sp.
#[inline(always)]
fn peek_at(arena_ptr: *mut Slot, sp: Sp, depth: usize) -> Slot {
    unsafe { arena_read(arena_ptr, sp - 1 - depth) }
}

/// Overwrite the top (slot `sp-1`) in place, sp unchanged.
#[inline(always)]
fn set_top(arena_ptr: *mut Slot, sp: Sp, val: Slot) {
    unsafe { arena_write(arena_ptr, sp - 1, val); }
}

/// Read a local variable by index.
#[inline(always)]
fn load_local(frame: &Frame, arena_ptr: *mut Slot, idx: usize) -> Slot {
    unsafe { arena_read(arena_ptr, frame.local_start + idx) }
}

/// Write a local variable by index.
#[inline(always)]
fn store_local(frame: &Frame, arena_ptr: *mut Slot, idx: usize, val: Slot) {
    unsafe {
        arena_write(arena_ptr, frame.local_start + idx, val);
    }
}

// ─── Loads ───────────────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_iload(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = load_local(frame, arena_ptr, idx);
    push(frame, arena_ptr, sp, val)
}

#[inline(always)]
pub(crate) fn op_aload(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = load_local(frame, arena_ptr, idx);
    push(frame, arena_ptr, sp, val)
}

#[inline(always)]
pub(crate) fn op_fload(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = load_local(frame, arena_ptr, idx);
    push(frame, arena_ptr, sp, val)
}

#[inline(always)]
pub(crate) fn op_lload(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = load_local(frame, arena_ptr, idx);
    push_cat2(frame, arena_ptr, sp, val)
}

#[inline(always)]
pub(crate) fn op_dload(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = load_local(frame, arena_ptr, idx);
    push_cat2(frame, arena_ptr, sp, val)
}

// ─── Stores ──────────────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_istore(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = unsafe { arena_read(arena_ptr, sp - 1) };
    store_local(frame, arena_ptr, idx, val);
    sp - 1
}

#[inline(always)]
pub(crate) fn op_astore(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = unsafe { arena_read(arena_ptr, sp - 1) };
    store_local(frame, arena_ptr, idx, val);
    sp - 1
}

#[inline(always)]
pub(crate) fn op_fstore(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = unsafe { arena_read(arena_ptr, sp - 1) };
    store_local(frame, arena_ptr, idx, val);
    sp - 1
}

#[inline(always)]
pub(crate) fn op_lstore(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize) -> Sp {
    let val = unsafe { arena_read(arena_ptr, sp - 2) };
    store_local(frame, arena_ptr, idx, val);
    sp - 2
}

#[inline(always)]
pub(crate) fn op_dstore(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, idx: usize) -> Sp {
    let val = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } };
    store_local(frame, arena_ptr, idx, val);
    sp
}

// ─── Constants ───────────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_iconst(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, val: i32) -> Sp {
    sp = push(frame, arena_ptr, sp, Slot::int(val));
    sp
}

#[inline(always)]
pub(crate) fn op_aconstnull(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    sp = push(frame, arena_ptr, sp, Slot::NULL);
    sp
}

#[inline(always)]
pub(crate) fn op_lconst(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, val: i64) -> Sp {
    sp = push_cat2(frame, arena_ptr, sp, Slot::long(val));
    sp
}

#[inline(always)]
pub(crate) fn op_fconst(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, val: f32) -> Sp {
    sp = push(frame, arena_ptr, sp, Slot::float(val));
    sp
}

#[inline(always)]
pub(crate) fn op_dconst(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, val: f64) -> Sp {
    sp = push_cat2(frame, arena_ptr, sp, Slot::double(val));
    sp
}

// ─── Integer Arithmetic ──────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_iadd(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a.wrapping_add(b)));
    sp
}

#[inline(always)]
pub(crate) fn op_isub(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a.wrapping_sub(b)));
    sp
}

#[inline(always)]
pub(crate) fn op_imul(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a.wrapping_mul(b)));
    sp
}

#[inline(always)]
pub(crate) fn op_ineg(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    set_top(arena_ptr, sp, Slot::int(v.wrapping_neg()));
    sp
}

#[inline(always)]
pub(crate) fn op_iand(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a & b));
    sp
}

#[inline(always)]
pub(crate) fn op_ior(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a | b));
    sp
}

#[inline(always)]
pub(crate) fn op_ixor(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a ^ b));
    sp
}

#[inline(always)]
pub(crate) fn op_ishl(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(
        arena_ptr, sp,
        Slot::int(((a as u32) << (b & 0x1F)) as i32),
    );
    sp
}

#[inline(always)]
pub(crate) fn op_ishr(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::int(a >> (b & 0x1F)));
    sp
}

#[inline(always)]
pub(crate) fn op_iushr(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_int();
    let a = peek_at(arena_ptr, sp, 1).as_int();
    sp -= 1;
    set_top(
        arena_ptr, sp,
        Slot::int(((a as u32) >> (b & 0x1F)) as i32),
    );
    sp
}

#[inline(always)]
pub(crate) fn op_iinc(frame: &Frame, arena_ptr: *mut Slot, sp: Sp, idx: usize, cnst: i32) -> Sp {
    let ptr = unsafe { arena_ptr.add(frame.local_start + idx) };
    let val = unsafe { (*ptr).as_int() };
    unsafe {
        *ptr = Slot::int(val.wrapping_add(cnst));
    }
    sp
}

// ─── Long Arithmetic ─────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_ladd(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a.wrapping_add(b)));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lsub(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a.wrapping_sub(b)));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lmul(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a.wrapping_mul(b)));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lneg(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(v.wrapping_neg()));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_land(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a & b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lor(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a | b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lxor(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(a ^ b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lshl(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let shift = { sp -= 1; unsafe { arena_read(arena_ptr, sp) } }.as_int();
    let v = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(v << ((shift & 0x3F) as u32)));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lshr(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let shift = { sp -= 1; unsafe { arena_read(arena_ptr, sp) } }.as_int();
    let v = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::long(v >> ((shift & 0x3F) as u32)));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lushr(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let shift = { sp -= 1; unsafe { arena_read(arena_ptr, sp) } }.as_int();
    let v = peek_cat2(arena_ptr, sp).as_long();
    unsafe {
        arena_write(arena_ptr, sp - 2,
            Slot::long(((v as u64) >> ((shift & 0x3F) as u32)) as i64));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_lcmp(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let a = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    let r = match a.cmp(&b) {
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Less => -1,
    };
    sp = push(frame, arena_ptr, sp, Slot::int(r));
    sp
}

// ─── Float Arithmetic ────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_fadd(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_float();
    let a = peek_at(arena_ptr, sp, 1).as_float();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::float(a + b));
    sp
}

#[inline(always)]
pub(crate) fn op_fsub(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_float();
    let a = peek_at(arena_ptr, sp, 1).as_float();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::float(a - b));
    sp
}

#[inline(always)]
pub(crate) fn op_fmul(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_float();
    let a = peek_at(arena_ptr, sp, 1).as_float();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::float(a * b));
    sp
}

#[inline(always)]
pub(crate) fn op_frem(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = peek(arena_ptr, sp).as_float();
    let a = peek_at(arena_ptr, sp, 1).as_float();
    sp -= 1;
    set_top(arena_ptr, sp, Slot::float(a % b));
    sp
}

#[inline(always)]
pub(crate) fn op_fneg(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_float();
    set_top(arena_ptr, sp, Slot::float(-v));
    sp
}

#[inline(always)]
pub(crate) fn op_fcmp(arena_ptr: *mut Slot, mut sp: Sp, is_fcmpg: bool) -> Sp {
    let b = peek(arena_ptr, sp).as_float();
    let a = peek_at(arena_ptr, sp, 1).as_float();
    sp -= 1;
    let r = if f32::is_nan(a) || f32::is_nan(b) {
        if is_fcmpg {
            1
        } else {
            -1
        }
    } else if a > b {
        1
    } else if a == b {
        0
    } else {
        -1
    };
    set_top(arena_ptr, sp, Slot::int(r));
    sp
}

// ─── Double Arithmetic ───────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_dadd(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let a = peek_cat2(arena_ptr, sp).as_double();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::double(a + b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_dsub(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let a = peek_cat2(arena_ptr, sp).as_double();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::double(a - b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_dmul(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let a = peek_cat2(arena_ptr, sp).as_double();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::double(a * b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_drem(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let a = peek_cat2(arena_ptr, sp).as_double();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::double(a % b));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_dneg(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek_cat2(arena_ptr, sp).as_double();
    unsafe {
        arena_write(arena_ptr, sp - 2, Slot::double(-v));
    }
    sp
}

#[inline(always)]
pub(crate) fn op_dcmp(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp, is_dcmpg: bool) -> Sp {
    let b = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let a = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    let r = if f64::is_nan(a) || f64::is_nan(b) {
        if is_dcmpg {
            1
        } else {
            -1
        }
    } else if a > b {
        1
    } else if a == b {
        0
    } else {
        -1
    };
    sp = push(frame, arena_ptr, sp, Slot::int(r));
    sp
}

// ─── Conversions ─────────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_i2l(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    // Overwrite current slot with long value, then bump by 1 extra for cat2
    set_top(arena_ptr, sp, Slot::long(v as i64));
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_i2f(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    set_top(arena_ptr, sp, Slot::float(v as f32));
    sp
}

#[inline(always)]
pub(crate) fn op_i2d(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    // Overwrite current slot with double value, then bump by 1 extra for cat2
    set_top(arena_ptr, sp, Slot::double(v as f64));
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_i2b(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    set_top(arena_ptr, sp, Slot::int(v as i8 as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_i2c(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    set_top(arena_ptr, sp, Slot::int((v & 0xFFFF) as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_i2s(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_int();
    set_top(arena_ptr, sp, Slot::int(v as i16 as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_l2i(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    sp = push(frame, arena_ptr, sp, Slot::int(v as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_l2f(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    sp = push(frame, arena_ptr, sp, Slot::float(v as f32));
    sp
}

#[inline(always)]
pub(crate) fn op_l2d(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_long();
    sp = push_cat2(frame, arena_ptr, sp, Slot::double(v as f64));
    sp
}

#[inline(always)]
pub(crate) fn op_f2i(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_float();
    set_top(arena_ptr, sp, Slot::int(v as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_f2l(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_float();
    // Overwrite current slot with long value, then bump by 1 extra for cat2
    set_top(arena_ptr, sp, Slot::long(v as i64));
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_f2d(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = peek(arena_ptr, sp).as_float();
    // Overwrite current slot with double value, then bump by 1 extra for cat2
    set_top(arena_ptr, sp, Slot::double(v as f64));
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_d2i(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    sp = push(frame, arena_ptr, sp, Slot::int(v as i32));
    sp
}

#[inline(always)]
pub(crate) fn op_d2l(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    sp = push_cat2(frame, arena_ptr, sp, Slot::long(v as i64));
    sp
}

#[inline(always)]
pub(crate) fn op_d2f(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v = { sp -= 2; unsafe { arena_read(arena_ptr, sp) } }.as_double();
    sp = push(frame, arena_ptr, sp, Slot::float(v as f32));
    sp
}

// ─── Stack Manipulation ──────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_pop(frame: &mut Frame) {
    frame.stack_top -= 1;
}

#[inline(always)]
pub(crate) fn op_pop2(frame: &mut Frame) {
    frame.stack_top -= 2;
}

#[inline(always)]
pub(crate) fn op_dup(frame: &Frame, arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let val = peek(arena_ptr, sp);
    sp = push(frame, arena_ptr, sp, val);
    sp
}

#[inline(always)]
pub(crate) fn op_dup_x1(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v1 = peek(arena_ptr, sp);
    let v2 = peek_at(arena_ptr, sp, 1);
    unsafe {
        arena_write(arena_ptr, sp, v1);
    }
    unsafe {
        arena_write(arena_ptr, sp - 1, v2);
    }
    unsafe {
        arena_write(arena_ptr, sp - 2, v1);
    }
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_dup_x2(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v1 = peek(arena_ptr, sp);
    let v2 = peek_at(arena_ptr, sp, 1);
    let v3 = peek_at(arena_ptr, sp, 2);
    unsafe {
        arena_write(arena_ptr, sp, v1);
    }
    unsafe {
        arena_write(arena_ptr, sp - 1, v2);
    }
    unsafe {
        arena_write(arena_ptr, sp - 2, v3);
    }
    unsafe {
        arena_write(arena_ptr, sp - 3, v1);
    }
    sp += 1;
    sp
}

#[inline(always)]
pub(crate) fn op_dup2(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v1 = peek(arena_ptr, sp);
    let v2 = peek_at(arena_ptr, sp, 1);
    unsafe {
        arena_write(arena_ptr, sp, v2);
    }
    unsafe {
        arena_write(arena_ptr, sp + 1, v1);
    }
    sp += 2;
    sp
}

#[inline(always)]
pub(crate) fn op_dup2_x1(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    let v1 = peek(arena_ptr, sp);
    let v2 = peek_at(arena_ptr, sp, 1);
    let v3 = peek_at(arena_ptr, sp, 2);
    unsafe {
        arena_write(arena_ptr, sp + 1, v1);
    }
    unsafe {
        arena_write(arena_ptr, sp, v2);
    }
    unsafe {
        arena_write(arena_ptr, sp - 1, v3);
    }
    unsafe {
        arena_write(arena_ptr, sp - 2, v1);
    }
    unsafe {
        arena_write(arena_ptr, sp - 3, v2);
    }
    sp += 2;
    sp
}

#[inline(always)]
pub(crate) fn op_dup2_x2(arena_ptr: *mut Slot, mut sp: Sp) -> Sp {
    // .., a, b, c, d → .., c, d, a, b, c, d (TemplateTable::dup2_x2)
    let d = peek(arena_ptr, sp);
    let c = peek_at(arena_ptr, sp, 1);
    let b = peek_at(arena_ptr, sp, 2);
    let a = peek_at(arena_ptr, sp, 3);
    unsafe {
        arena_write(arena_ptr, sp + 1, d);
        arena_write(arena_ptr, sp, c);
        arena_write(arena_ptr, sp - 1, b);
        arena_write(arena_ptr, sp - 2, a);
        arena_write(arena_ptr, sp - 3, d);
        arena_write(arena_ptr, sp - 4, c);
    }
    sp += 2;
    sp
}

#[inline(always)]
pub(crate) fn op_swap(arena_ptr: *mut Slot, sp: Sp) -> Sp {
    let v1 = peek(arena_ptr, sp);
    let v2 = peek_at(arena_ptr, sp, 1);
    unsafe {
        arena_write(arena_ptr, sp - 1, v2);
    }
    unsafe {
        arena_write(arena_ptr, sp - 2, v1);
    }
    sp
}


// ─── Null Branches ───────────────────────────────────────────────────────────

#[inline(always)]
pub(crate) fn op_ifnull(frame: &mut Frame, arena_ptr: *mut Slot, mut sp: Sp, code: *const u8, pc: usize) -> Sp {
    let v = { sp -= 1; unsafe { arena_read(arena_ptr, sp) } };
    let hi = unsafe { *code.add(pc + 1) } as u16;
    let lo = unsafe { *code.add(pc + 2) } as u16;
    let offset = ((hi << 8) | lo) as i16;
    frame.pc = pc + 3;
    if v == Slot::NULL {
        frame.pc = (pc as i32 + offset as i32) as usize;
    }
    sp
}

#[inline(always)]
pub(crate) fn op_ifnonnull(frame: &mut Frame, arena_ptr: *mut Slot, mut sp: Sp, code: *const u8, pc: usize) -> Sp {
    let v = { sp -= 1; unsafe { arena_read(arena_ptr, sp) } };
    let hi = unsafe { *code.add(pc + 1) } as u16;
    let lo = unsafe { *code.add(pc + 2) } as u16;
    let offset = ((hi << 8) | lo) as i16;
    frame.pc = pc + 3;
    if v != Slot::NULL {
        frame.pc = (pc as i32 + offset as i32) as usize;
    }
    sp
}

// ─── GOTO_W ─────────────────────────────────────────────────────────────────

#[inline(always)]
pub fn op_goto_w(frame: &mut Frame, code: *const u8, pc: usize) {
    let b1 = unsafe { *code.add(frame.pc) } as i32;
    let b2 = unsafe { *code.add(frame.pc + 1) } as i32;
    let b3 = unsafe { *code.add(frame.pc + 2) } as i32;
    let b4 = unsafe { *code.add(frame.pc + 3) } as i32;
    frame.pc = (pc as i32 + ((b1 << 24) | (b2 << 16) | (b3 << 8) | b4)) as usize;
}

// ─── Monitors ───────────────────────────────────────────────────────────────


#[inline(always)]
pub(crate) fn op_if_acmpeq(frame: &mut Frame, arena_ptr: *mut Slot, mut sp: Sp, code: *const u8, pc: usize) -> Sp {
    let v2 = peek(arena_ptr, sp);
    let v1 = peek_at(arena_ptr, sp, 1);
    sp -= 2;
    let hi = unsafe { *code.add(pc + 1) } as u16;
    let lo = unsafe { *code.add(pc + 2) } as u16;
    let offset = ((hi << 8) | lo) as i16;
    frame.pc = pc + 3;
    if v1 == v2 {
        frame.pc = (pc as i32 + offset as i32) as usize;
    }
    sp
}

#[inline(always)]
pub(crate) fn op_if_acmpne(frame: &mut Frame, arena_ptr: *mut Slot, mut sp: Sp, code: *const u8, pc: usize) -> Sp {
    let v2 = peek(arena_ptr, sp);
    let v1 = peek_at(arena_ptr, sp, 1);
    sp -= 2;
    let hi = unsafe { *code.add(pc + 1) } as u16;
    let lo = unsafe { *code.add(pc + 2) } as u16;
    let offset = ((hi << 8) | lo) as i16;
    frame.pc = pc + 3;
    if v1 != v2 {
        frame.pc = (pc as i32 + offset as i32) as usize;
    }
    sp
}

// ─── #[cfg(test)] shims: old (&mut Frame,...) signatures for unit tests ──
// Thread the register-resident sp through frame.stack_top so existing
// opcode unit tests (test_slot/integer/float/reference) call unchanged.
#[cfg(test)]
pub mod test_ops {
    use super::*;
    #[inline] pub fn op_aconstnull(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_aconstnull(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_aload(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_aload(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_astore(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_astore(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_d2f(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_d2f(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_d2i(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_d2i(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_d2l(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_d2l(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dadd(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dadd(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dcmp(frame: &mut Frame, arena_ptr: *mut Slot, is_dcmpg: bool) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dcmp(frame, arena_ptr, s, is_dcmpg); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dconst(frame: &mut Frame, arena_ptr: *mut Slot, val: f64) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dconst(frame, arena_ptr, s, val); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dload(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dload(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dmul(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dmul(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dneg(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dneg(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_drem(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_drem(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dstore(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dstore(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dsub(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dsub(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dup(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dup(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dup2(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dup2(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dup2_x1(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dup2_x1(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dup_x1(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dup_x1(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_dup_x2(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_dup_x2(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_f2d(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_f2d(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_f2i(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_f2i(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_f2l(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_f2l(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fadd(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fadd(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fcmp(frame: &mut Frame, arena_ptr: *mut Slot, is_fcmpg: bool) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fcmp(arena_ptr, s, is_fcmpg); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fconst(frame: &mut Frame, arena_ptr: *mut Slot, val: f32) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fconst(frame, arena_ptr, s, val); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fload(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fload(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fmul(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fmul(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fneg(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fneg(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_frem(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_frem(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fstore(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fstore(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_fsub(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_fsub(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2b(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2b(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2c(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2c(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2d(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2d(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2f(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2f(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2l(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2l(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_i2s(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_i2s(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iadd(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iadd(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iand(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iand(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iconst(frame: &mut Frame, arena_ptr: *mut Slot, val: i32) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iconst(frame, arena_ptr, s, val); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_if_acmpeq(frame: &mut Frame, arena_ptr: *mut Slot, code: *const u8, pc: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_if_acmpeq(frame, arena_ptr, s, code, pc); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_if_acmpne(frame: &mut Frame, arena_ptr: *mut Slot, code: *const u8, pc: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_if_acmpne(frame, arena_ptr, s, code, pc); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ifnonnull(frame: &mut Frame, arena_ptr: *mut Slot, code: *const u8, pc: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ifnonnull(frame, arena_ptr, s, code, pc); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ifnull(frame: &mut Frame, arena_ptr: *mut Slot, code: *const u8, pc: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ifnull(frame, arena_ptr, s, code, pc); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iinc(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize, cnst: i32) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iinc(frame, arena_ptr, s, idx, cnst); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iload(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iload(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_imul(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_imul(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ineg(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ineg(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ior(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ior(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ishl(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ishl(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ishr(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ishr(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_istore(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_istore(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_isub(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_isub(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_iushr(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_iushr(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ixor(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ixor(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_l2d(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_l2d(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_l2f(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_l2f(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_l2i(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_l2i(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_ladd(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_ladd(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_land(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_land(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lcmp(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lcmp(frame, arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lconst(frame: &mut Frame, arena_ptr: *mut Slot, val: i64) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lconst(frame, arena_ptr, s, val); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lload(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lload(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lmul(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lmul(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lneg(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lneg(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lor(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lor(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lshl(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lshl(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lshr(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lshr(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lstore(frame: &mut Frame, arena_ptr: *mut Slot, idx: usize) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lstore(frame, arena_ptr, s, idx); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lsub(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lsub(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lushr(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lushr(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_lxor(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_lxor(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
    #[inline] pub fn op_swap(frame: &mut Frame, arena_ptr: *mut Slot) { let s = Sp::at(arena_ptr, frame.stack_top); let ns = super::op_swap(arena_ptr, s); frame.stack_top = ns.index(arena_ptr); }
}
