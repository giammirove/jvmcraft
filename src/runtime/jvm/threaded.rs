//! Threaded (tail-call) interpreter fast path — the HotSpot template
//! interpreter's dispatch model, expressed in Rust.
//!
//! Each bytecode is its own small function. Interpreter state travels in the
//! argument registers (x86-64 SysV: rdi=pc, rsi=sp, rdx=locals, rcx=ctx,
//! r8=dispatch table, r9/xmm0/xmm1=top of stack), and every handler ends with its own
//! "load next opcode → indirect jump" (`become`, a guaranteed tail call), so:
//!
//!  * state is pinned in registers across bytecodes — nothing spills, the way
//!    HotSpot pins bcp/locals/sp in r13/r14/rsp;
//!  * each handler has its own dispatch branch, so the predictor learns
//!    per-bytecode successor patterns (HotSpot's `dispatch_next` per template).
//!
//! Handlers implement only the non-allocating, non-throwing fast paths. Any
//! other case — an opcode with no handler, an unresolved cache entry, a null
//! receiver, an out-of-bounds index, a zero divisor, an armed safepoint on a
//! back-edge — *bails*: it returns `Exit { pc, sp }` with `pc` at the opcode
//! that was NOT executed and the operand stack exactly as it was before it.
//! `dispatch_loop_inner` then runs that bytecode through its regular arm
//! (which throws, resolves, polls, invokes … exactly as without this module)
//! and re-enters here at the next bytecode.
//!
//! GC safety: nothing in this module allocates, parks or polls, and the thread
//! holds HeapAccess while it runs, so no collection can run (and no object can
//! move) while state lives only in registers. Every safepoint is taken by the
//! regular loop after a bail, with `frame.pc` / `frame.stack_top` written back.
//!
//! Requires nightly (`explicit_tail_calls`); enabled by the `threaded` feature.

// !(a >= b) is also true for NaN, as the bytecodes need it.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

#![allow(unused_unsafe)] // the macros have unsafe blocks of their own, for use outside of one too

use super::link_resolver::{PUTFIELD, PUTSTATIC};
use crate::class_loader::class_file::{MethodEntry, ResolvedFieldEntry, TosState};
use crate::runtime::oopmap::bytecodes::fast;
use crate::runtime::types::ElemType;
use super::hot_ops::{self, Sp};
use super::{has_finalizer, JavaThread};
use crate::class_loader::class_file::ClassFile;
use crate::runtime::compressed_oops::NarrowOop;
use crate::runtime::frame::Frame;
use crate::runtime::types::Slot;
use crate::runtime::jvm::vm;

/// Per-entry context. Lives on `dispatch_loop_inner`'s stack; `frame`/`cls`
/// are refreshed before every `enter`.
#[repr(C)]
pub(crate) struct Ctx {
    pub(crate) arena_ptr: *mut Slot,
    pub(crate) frame: *mut Frame,
    pub(crate) cls: *const ClassFile,
    pub(crate) jvm: *mut JavaThread,
    /// dispatch_loop_inner's `min_frames`: a return that would drop below it
    /// hands back to the regular loop (which returns to its Rust caller).
    pub(crate) min_frames: usize,
    /// JVMCRAFT_RETTRACE set: returns hand back to the regular loop (which
    /// traces them). Read once per dispatch-loop entry, not per return.
    pub(crate) rettrace: bool,
    /// TABLE or COUNTING_TABLE.
    #[cfg(jit)]
    pub(crate) table: *const Handler,
    /// For EXIT_RETURNED.
    #[cfg(jit)]
    pub(crate) result: Option<Slot>,
    /// The VM safepoint polling word (SafepointPoll::word) and this
    /// thread's async-exception word: a back-edge poll is one load of each.
    pub(crate) poll: *const std::sync::atomic::AtomicU32,
    pub(crate) async_exc: *const Slot,
}

/// `Exit.pc == null` signals a state change the regular loop must act on;
/// `Exit.sp` then carries which one. Frame state is already written back.
/// EXIT_BREAK: a Java exception is pending → `break 'dispatch`.
pub(crate) const EXIT_BREAK: usize = 1;
/// EXIT_RELOAD: the top frame changed and needs the regular retarget
/// (`reload_frame!`: shutdown poll, progress hook) → `continue 'dispatch`.
pub(crate) const EXIT_RELOAD: usize = 2;
/// EXIT_INVOKE_SLOW: an invoke's fast path declined; `frame.pc` is at its
/// operand → the regular arm's slow path (`exec_invoke*`) runs directly,
/// without re-attempting the fast path.
pub(crate) const EXIT_INVOKE_SLOW: usize = 3;
/// EXIT_RETURNED: the frame that the loop was entered for is gone, with its result in
/// `Ctx::result` → return to the Rust caller.
#[cfg(jit)]
pub(crate) const EXIT_RETURNED: usize = 4;
#[inline(always)]
fn special(kind: usize) -> Exit { Exit::new(std::ptr::null(), kind as *mut Slot) }

/// Where threaded execution stopped: `pc` points at the opcode to run next
/// (not yet executed), `sp` is the operand-stack top.
#[cfg(target_pointer_width = "64")]
#[repr(C)]
pub(crate) struct Exit { pc: *const u8, sp: *mut Slot }

#[cfg(target_pointer_width = "64")]
impl Exit {
    #[inline(always)]
    fn new(pc: *const u8, sp: *mut Slot) -> Self { Exit { pc, sp } }
    #[inline(always)]
    pub(crate) fn pc(&self) -> *const u8 { self.pc }
    #[inline(always)]
    pub(crate) fn sp(&self) -> *mut Slot { self.sp }
}

/// In WebAssembly one number, as a function that returns something in memory can't end in a tail call.
#[cfg(target_pointer_width = "32")]
#[repr(transparent)]
pub(crate) struct Exit(u64);

#[cfg(target_pointer_width = "32")]
impl Exit {
    #[inline(always)]
    fn new(pc: *const u8, sp: *mut Slot) -> Self { Exit((pc as usize as u64) << 32 | sp as usize as u64) }
    #[inline(always)]
    pub(crate) fn pc(&self) -> *const u8 { (self.0 >> 32) as usize as *const u8 }
    #[inline(always)]
    pub(crate) fn sp(&self) -> *mut Slot { self.0 as usize as *mut Slot }
}

/// The float and double top-of-stack registers (HotSpot keeps both in xmm0).
/// Uninitialized unless the state says otherwise, so that passing them on costs
/// nothing.
type Ft = std::mem::MaybeUninit<f32>;
type Dt = std::mem::MaybeUninit<f64>;

type HFn = unsafe fn(*const u8, *mut Slot, *mut Slot, *mut Ctx, *const Handler, u64, Ft, Dt) -> Exit;

#[derive(Copy, Clone)]
#[repr(transparent)]
pub(crate) struct Handler(HFn);

/// Run bytecodes starting at `pc` until one needs the regular loop.
#[inline(always)]
pub(crate) unsafe fn enter(pc: *const u8, sp: *mut Slot, locals: *mut Slot, ctx: *mut Ctx) -> Exit {
    unsafe {
        #[cfg(not(jit))]
        let t = TABLE.as_ptr();
        #[cfg(jit)]
        let t = (*ctx).table;
        let h = *t.add(*pc as usize);
        (h.0)(pc, sp, locals, ctx, t, 0, Ft::uninit(), Dt::uninit())
    }
}

/// Default handler: hand the bytecode to the regular loop.
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn bail(pc: *const u8, sp: *mut Slot, _l: *mut Slot, _c: *mut Ctx, _t: *const Handler, _tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    Exit::new(pc, sp)
}

/// The same conditions under which the regular loop's back-edge `safepoint!`
/// does anything. When armed, the branch bails so that `safepoint!` runs.
#[inline(always)]
unsafe fn poll_armed(c: *mut Ctx) -> bool {
    // HotSpot's interpreter back-edge poll: test the polling word; the slow
    // path (the regular loop's safepoint!) evaluates what armed it.
    unsafe {
        (*(*c).poll).load(std::sync::atomic::Ordering::Acquire) != 0
            || (*(*c).async_exc).0 != 0
    }
}

#[inline(always)]
unsafe fn guard_on() -> bool {
    super::super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed)
}

/// Tail-dispatch to the handler of the opcode at `$pc`.
macro_rules! next {
    ($pc:expr, $sp:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let npc: *const u8 = $pc;
        let nsp: *mut Slot = $sp;
        let h = unsafe { *$t.add(*npc as usize) };
        unsafe { become (h.0)(npc, nsp, $l, $c, $t, $tos, Ft::uninit(), Dt::uninit()) }
    }};
}

/// Define a handler. The body evaluates to `(len, new_sp)`: the instruction
/// length and the new stack top; it may `return Exit {..}` to bail or
/// `jump!(target_pc, new_sp)` to branch.
macro_rules! handler {
    ($name:ident, |$pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident| $body:block) => {
        #[inline(never)]
        #[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
        #[allow(unused_variables)]
        unsafe fn $name($pc: *const u8, $sp: *mut Slot, $l: *mut Slot, $c: *mut Ctx, $t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            let (len, nsp): (usize, *mut Slot) = unsafe { $body };
            next!(unsafe { $pc.add(len) }, nsp, $l, $c, $t, tos)
        }
    };
}

/// A handler that maps to a `hot_ops` sp-threaded helper (exact same code the
/// regular loop runs for this opcode).
macro_rules! sp_op {
    ($name:ident, $len:expr, |$f:ident, $a:ident, $s:ident| $e:expr) => {
        handler!($name, |pc, sp, l, c, t| {
            let $f: &Frame = &*(*c).frame;
            let $a = (*c).arena_ptr;
            let $s = Sp(sp);
            let r: Sp = $e;
            ($len, r.0)
        });
    };
}

/// Bail out of a handler: run this bytecode in the regular loop.
macro_rules! bail {
    ($pc:ident, $sp:ident) => {
        return Exit::new($pc, $sp)
    };
}

#[inline(always)]
unsafe fn u8_at(pc: *const u8, off: usize) -> u8 { unsafe { *pc.add(off) } }
#[inline(always)]
unsafe fn i16_at(pc: *const u8, off: usize) -> i16 {
    unsafe { (((*pc.add(off) as u16) << 8) | (*pc.add(off + 1) as u16)) as i16 }
}
#[inline(always)]
unsafe fn u16_at(pc: *const u8, off: usize) -> usize {
    unsafe { ((*pc.add(off) as usize) << 8) | (*pc.add(off + 1) as usize) }
}
#[inline(always)]
unsafe fn rd(sp: *mut Slot, back: usize) -> Slot { unsafe { *sp.sub(back) } }

// ─── Constants ──────────────────────────────────────────────────────────────
handler!(op_nop, |pc, sp, l, c, t| { (1, sp) });

// ldc: Integer/Float constants only (as the regular hot arm).
// ldc_w: same cases as hot_ldcw (Integer, Float, resolved String).
handler!(op_ldc_w, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() { bail!(pc, sp); }
    let cls = &*cls;
    let index = u16_at(pc, 1);
    match cls.constant_pool.tags[index] {
        3 => *sp = Slot::int(cls.constant_pool.values[index] as i32),
        4 => *sp = Slot::float(f32::from_bits(cls.constant_pool.values[index] as u32)),
        _ => match cls.ldc_resolved_reference(index) {
            Some(r) => *sp = Slot::obj_ref(r),
            None => bail!(pc, sp),
        },
    }
    (3, sp.add(1))
});
// ldc2_w: precomputed J/D constants; CONSTANT_Dynamic (17) needs its bootstrap.

macro_rules! store_idx {
    ($name:ident, $w:expr) => {
        handler!($name, |pc, sp, l, c, t| {
            let s = sp.sub($w);
            *l.add(u8_at(pc, 1) as usize) = *s;
            (2, s)
        });
    };
}
macro_rules! store_n {
    ($name:ident, $n:expr, $w:expr) => {
        handler!($name, |pc, sp, l, c, t| {
            let s = sp.sub($w);
            *l.add($n) = *s;
            (1, s)
        });
    };
}

store_idx!(op_istore, 1); store_idx!(op_lstore, 2); store_idx!(op_fstore, 1); store_idx!(op_dstore, 2); store_idx!(op_astore, 1);
store_n!(op_istore_0, 0, 1); store_n!(op_istore_1, 1, 1); store_n!(op_istore_2, 2, 1); store_n!(op_istore_3, 3, 1);
store_n!(op_lstore_0, 0, 2); store_n!(op_lstore_1, 1, 2); store_n!(op_lstore_2, 2, 2); store_n!(op_lstore_3, 3, 2);
store_n!(op_fstore_0, 0, 1); store_n!(op_fstore_1, 1, 1); store_n!(op_fstore_2, 2, 1); store_n!(op_fstore_3, 3, 1);
store_n!(op_dstore_0, 0, 2); store_n!(op_dstore_1, 1, 2); store_n!(op_dstore_2, 2, 2); store_n!(op_dstore_3, 3, 2);
store_n!(op_astore_0, 0, 1); store_n!(op_astore_1, 1, 1); store_n!(op_astore_2, 2, 1); store_n!(op_astore_3, 3, 1);
handler!(op_iinc, |pc, sp, l, c, t| {
    let p = l.add(u8_at(pc, 1) as usize);
    *p = Slot::int((*p).as_int().wrapping_add(u8_at(pc, 2) as i8 as i32));
    (3, sp)
});

// ─── Arrays (null / bounds failures bail: the regular arm throws) ───────────
/// Pointer to element `arr[idx]` of an array of `T`, or None if the access must
/// throw.
#[inline(always)]
unsafe fn elem<T>(arr: Slot, idx: Slot) -> Option<*mut T> {
    let r = arr.as_ref();
    if r == 0 { return None; }
    let len = unsafe { (*(r as *const crate::runtime::types::Oop)).len } as usize;
    let i = idx.as_int() as usize;
    if i >= len { return None; }
    Some(unsafe { ((r as usize + const { crate::runtime::types::array_base_offset(size_of::<T>().ilog2() as usize) }) as *mut T).add(i) })
}
macro_rules! xaload {
    ($name:ident, $w:expr, |$v:ident: $t:ty| $conv:expr) => {
        handler!($name, |pc, sp, l, c, t| {
            let Some(e) = elem::<$t>(rd(sp, 2), rd(sp, 1)) else { bail!(pc, sp) };
            let $v: $t = *e;
            let s = sp.sub(2);
            *s = $conv;
            (1, s.add($w))
        });
    };
}
xaload!(op_iaload, 1, |v: i32| Slot::int(v));
xaload!(op_laload, 2, |v: Slot| v);
xaload!(op_faload, 1, |v: i32| Slot::int(v));
xaload!(op_daload, 2, |v: Slot| v);
xaload!(op_aaload, 1, |v: NarrowOop| v.slot());
xaload!(op_baload, 1, |v: i8| Slot::int(v as i32));
xaload!(op_caload, 1, |v: u16| Slot::int(v as i32));
xaload!(op_saload, 1, |v: i16| Slot::int(v as i32));
macro_rules! xastore {
    ($name:ident, $w:expr, $t:ty, |$arr:ident, $v:ident| $conv:expr) => {
        handler!($name, |pc, sp, l, c, t| {
            // [.., arr, idx, value(1|2)]
            let base = sp.sub(2 + $w);
            let $arr: Slot = *base;
            let Some(e) = elem::<$t>($arr, *base.add(1)) else { bail!(pc, sp) };
            let $v: Slot = *base.add(2);
            *e = $conv;
            (1, base)
        });
    };
}
xastore!(op_iastore, 1, i32, |_arr, v| v.as_int());
xastore!(op_lastore, 2, Slot, |_arr, v| v);
xastore!(op_fastore, 1, i32, |_arr, v| v.as_int());
xastore!(op_dastore, 2, Slot, |_arr, v| v);
xastore!(op_bastore, 1, i8, |arr, v| crate::runtime::types::bastore_value(arr.as_ref(), v.as_int()));
xastore!(op_castore, 1, u16, |_arr, v| v.as_int() as u16);
xastore!(op_sastore, 1, i16, |_arr, v| v.as_int() as i16);
handler!(op_arraylength, |pc, sp, l, c, t| {
    let r = rd(sp, 1).as_ref();
    if r == 0 { bail!(pc, sp); }
    let len = (*(r as *const crate::runtime::types::Oop)).len;
    *sp.sub(1) = Slot::int(len as i32);
    (1, sp)
});

// ─── Stack ──────────────────────────────────────────────────────────────────
handler!(op_pop, |pc, sp, l, c, t| { (1, sp.sub(1)) });
handler!(op_pop2, |pc, sp, l, c, t| { (1, sp.sub(2)) });
sp_op!(op_dup, 1, |f, a, s| hot_ops::op_dup(f, a, s));
sp_op!(op_dup_x1, 1, |f, a, s| hot_ops::op_dup_x1(a, s));
sp_op!(op_dup_x2, 1, |f, a, s| hot_ops::op_dup_x2(a, s));
sp_op!(op_dup2, 1, |f, a, s| hot_ops::op_dup2(a, s));
sp_op!(op_dup2_x1, 1, |f, a, s| hot_ops::op_dup2_x1(a, s));
sp_op!(op_dup2_x2, 1, |f, a, s| hot_ops::op_dup2_x2(a, s));
sp_op!(op_swap, 1, |f, a, s| hot_ops::op_swap(a, s));

// ─── Arithmetic ─────────────────────────────────────────────────────────────
sp_op!(op_iadd, 1, |f, a, s| hot_ops::op_iadd(a, s));
sp_op!(op_ladd, 1, |f, a, s| hot_ops::op_ladd(a, s));
sp_op!(op_fadd, 1, |f, a, s| hot_ops::op_fadd(a, s));
sp_op!(op_dadd, 1, |f, a, s| hot_ops::op_dadd(a, s));
sp_op!(op_isub, 1, |f, a, s| hot_ops::op_isub(a, s));
sp_op!(op_lsub, 1, |f, a, s| hot_ops::op_lsub(a, s));
sp_op!(op_fsub, 1, |f, a, s| hot_ops::op_fsub(a, s));
sp_op!(op_dsub, 1, |f, a, s| hot_ops::op_dsub(a, s));
sp_op!(op_imul, 1, |f, a, s| hot_ops::op_imul(a, s));
sp_op!(op_lmul, 1, |f, a, s| hot_ops::op_lmul(a, s));
sp_op!(op_fmul, 1, |f, a, s| hot_ops::op_fmul(a, s));
sp_op!(op_dmul, 1, |f, a, s| hot_ops::op_dmul(a, s));
// idiv/irem/ldiv/lrem: a zero divisor bails (the regular arm throws
// ArithmeticException). Arithmetic as hot_idiv/hot_irem/hot_ldiv/hot_lrem.
handler!(op_idiv, |pc, sp, l, c, t| {
    let b = rd(sp, 1).as_int();
    if b == 0 { bail!(pc, sp); }
    let a = rd(sp, 2).as_int();
    *sp.sub(2) = Slot::int(a.wrapping_div(b));
    (1, sp.sub(1))
});
handler!(op_irem, |pc, sp, l, c, t| {
    let b = rd(sp, 1).as_int();
    if b == 0 { bail!(pc, sp); }
    let a = rd(sp, 2).as_int();
    *sp.sub(2) = Slot::int(a.wrapping_sub(a.wrapping_div(b).wrapping_mul(b)));
    (1, sp.sub(1))
});
handler!(op_ldiv, |pc, sp, l, c, t| {
    let b = rd(sp, 2).as_long();
    if b == 0 { bail!(pc, sp); }
    let a = rd(sp, 4).as_long();
    let r = Slot::long(a.wrapping_div(b));
    *sp.sub(4) = r;
    *sp.sub(3) = r;
    (1, sp.sub(2))
});
handler!(op_lrem, |pc, sp, l, c, t| {
    let b = rd(sp, 2).as_long();
    if b == 0 { bail!(pc, sp); }
    let a = rd(sp, 4).as_long();
    let r = Slot::long(a.wrapping_sub(a.wrapping_div(b).wrapping_mul(b)));
    *sp.sub(4) = r;
    *sp.sub(3) = r;
    (1, sp.sub(2))
});
// fdiv/ddiv never throw (IEEE 754); same arithmetic as hot_fdiv/hot_ddiv.
handler!(op_fdiv, |pc, sp, l, c, t| {
    let b = rd(sp, 1).as_float();
    let a = rd(sp, 2).as_float();
    *sp.sub(2) = Slot::float(a / b);
    (1, sp.sub(1))
});
handler!(op_ddiv, |pc, sp, l, c, t| {
    let b = rd(sp, 2).as_double();
    let a = rd(sp, 4).as_double();
    let r = Slot::double(a / b);
    *sp.sub(4) = r;
    *sp.sub(3) = r;
    (1, sp.sub(2))
});
sp_op!(op_frem, 1, |f, a, s| hot_ops::op_frem(a, s));
sp_op!(op_drem, 1, |f, a, s| hot_ops::op_drem(a, s));
sp_op!(op_ineg, 1, |f, a, s| hot_ops::op_ineg(a, s));
sp_op!(op_lneg, 1, |f, a, s| hot_ops::op_lneg(a, s));
sp_op!(op_fneg, 1, |f, a, s| hot_ops::op_fneg(a, s));
sp_op!(op_dneg, 1, |f, a, s| hot_ops::op_dneg(a, s));
sp_op!(op_ishl, 1, |f, a, s| hot_ops::op_ishl(a, s));
sp_op!(op_lshl, 1, |f, a, s| hot_ops::op_lshl(a, s));
sp_op!(op_ishr, 1, |f, a, s| hot_ops::op_ishr(a, s));
sp_op!(op_lshr, 1, |f, a, s| hot_ops::op_lshr(a, s));
sp_op!(op_iushr, 1, |f, a, s| hot_ops::op_iushr(a, s));
sp_op!(op_lushr, 1, |f, a, s| hot_ops::op_lushr(a, s));
sp_op!(op_iand, 1, |f, a, s| hot_ops::op_iand(a, s));
sp_op!(op_land, 1, |f, a, s| hot_ops::op_land(a, s));
sp_op!(op_ior, 1, |f, a, s| hot_ops::op_ior(a, s));
sp_op!(op_lor, 1, |f, a, s| hot_ops::op_lor(a, s));
sp_op!(op_ixor, 1, |f, a, s| hot_ops::op_ixor(a, s));
sp_op!(op_lxor, 1, |f, a, s| hot_ops::op_lxor(a, s));

// ─── Conversions / comparisons ──────────────────────────────────────────────
sp_op!(op_i2l, 1, |f, a, s| hot_ops::op_i2l(a, s));
sp_op!(op_i2f, 1, |f, a, s| hot_ops::op_i2f(a, s));
sp_op!(op_i2d, 1, |f, a, s| hot_ops::op_i2d(a, s));
sp_op!(op_l2i, 1, |f, a, s| hot_ops::op_l2i(f, a, s));
sp_op!(op_l2f, 1, |f, a, s| hot_ops::op_l2f(f, a, s));
sp_op!(op_l2d, 1, |f, a, s| hot_ops::op_l2d(f, a, s));
sp_op!(op_f2i, 1, |f, a, s| hot_ops::op_f2i(a, s));
sp_op!(op_f2l, 1, |f, a, s| hot_ops::op_f2l(a, s));
sp_op!(op_f2d, 1, |f, a, s| hot_ops::op_f2d(a, s));
sp_op!(op_d2i, 1, |f, a, s| hot_ops::op_d2i(f, a, s));
sp_op!(op_d2l, 1, |f, a, s| hot_ops::op_d2l(f, a, s));
sp_op!(op_d2f, 1, |f, a, s| hot_ops::op_d2f(f, a, s));
sp_op!(op_i2b, 1, |f, a, s| hot_ops::op_i2b(a, s));
sp_op!(op_i2c, 1, |f, a, s| hot_ops::op_i2c(a, s));
sp_op!(op_i2s, 1, |f, a, s| hot_ops::op_i2s(a, s));
sp_op!(op_lcmp, 1, |f, a, s| hot_ops::op_lcmp(f, a, s));
sp_op!(op_fcmpl, 1, |f, a, s| hot_ops::op_fcmp(a, s, false));
sp_op!(op_fcmpg, 1, |f, a, s| hot_ops::op_fcmp(a, s, true));
sp_op!(op_dcmpl, 1, |f, a, s| hot_ops::op_dcmp(f, a, s, false));
sp_op!(op_dcmpg, 1, |f, a, s| hot_ops::op_dcmp(f, a, s, true));

// ─── Branches ───────────────────────────────────────────────────────────────
/// Before a jump by `$off`, in a `COUNT`ing handler: count it if it goes back.
macro_rules! count_branch {
    ($state:expr, $off:expr, $pc:expr, $sp:expr, $l:ident, $c:ident, $t:ident, $tos:expr, $ft:expr, $dt:expr) => {
        #[cfg(jit)]
        if COUNT && $off < 0 && unsafe { branched_back($c) } {
            unsafe { become notify_policy::<{ $state }>($pc.offset($off as isize), $sp, $l, $c, $t, $tos, $ft, $dt) }
        }
    };
}
#[cfg(jit)]
#[inline(always)]
unsafe fn branched_back(c: *mut Ctx) -> bool {
    unsafe { (*(*c).frame).method_ptr().as_ref() }.is_some_and(|m| m.compilation.branched_back())
}

/// Conditional branch: `$pop` slots consumed, `$cond` decides. A taken
/// back-edge with an armed poll bails *before* the branch executes, so the
/// regular loop re-runs it and takes the safepoint (same bci, same stack).
macro_rules! cond_branch {
    ($name:ident, $pop:expr, |$sp:ident| $cond:expr) => {
        #[inline(never)]
        #[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
        #[allow(unused_variables)]
        unsafe fn $name<const COUNT: bool>(pc: *const u8, $sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            let taken: bool = unsafe { $cond };
            if taken {
                let off = unsafe { i16_at(pc, 1) };
                if off < 0 && unsafe { poll_armed(c) } {
                    return Exit::new(pc, $sp);
                }
                count_branch!(V, off, pc, unsafe { $sp.sub($pop) }, l, c, t, tos, Ft::uninit(), Dt::uninit());
                next!(unsafe { pc.offset(off as isize) }, unsafe { $sp.sub($pop) }, l, c, t, tos)
            } else {
                next!(unsafe { pc.add(3) }, unsafe { $sp.sub($pop) }, l, c, t, tos)
            }
        }
    };
}
cond_branch!(op_ifeq, 1, |sp| rd(sp, 1).as_int() == 0);
cond_branch!(op_ifne, 1, |sp| rd(sp, 1).as_int() != 0);
cond_branch!(op_iflt, 1, |sp| rd(sp, 1).as_int() < 0);
cond_branch!(op_ifge, 1, |sp| rd(sp, 1).as_int() >= 0);
cond_branch!(op_ifgt, 1, |sp| rd(sp, 1).as_int() > 0);
cond_branch!(op_ifle, 1, |sp| rd(sp, 1).as_int() <= 0);
cond_branch!(op_if_icmpeq, 2, |sp| rd(sp, 2).as_int() == rd(sp, 1).as_int());
cond_branch!(op_if_icmpne, 2, |sp| rd(sp, 2).as_int() != rd(sp, 1).as_int());
cond_branch!(op_if_icmplt, 2, |sp| rd(sp, 2).as_int() < rd(sp, 1).as_int());
cond_branch!(op_if_icmpge, 2, |sp| rd(sp, 2).as_int() >= rd(sp, 1).as_int());
cond_branch!(op_if_icmpgt, 2, |sp| rd(sp, 2).as_int() > rd(sp, 1).as_int());
cond_branch!(op_if_icmple, 2, |sp| rd(sp, 2).as_int() <= rd(sp, 1).as_int());
cond_branch!(op_ifnull, 1, |sp| rd(sp, 1).as_ref() == 0);
cond_branch!(op_ifnonnull, 1, |sp| rd(sp, 1).as_ref() != 0);
// if_acmp*: with the stale-ref locator on, the regular arm checks operands.
cond_branch!(op_if_acmpeq_fast, 2, |sp| rd(sp, 2).as_ref() == rd(sp, 1).as_ref());
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_if_acmpeq<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    if unsafe { guard_on() } { return Exit::new(pc, sp); }
    unsafe { become op_if_acmpeq_fast::<COUNT>(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit()) }
}
cond_branch!(op_if_acmpne, 2, |sp| rd(sp, 2).as_ref() != rd(sp, 1).as_ref());
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_goto_w<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    let off = unsafe {
        ((*pc.add(1) as i32) << 24) | ((*pc.add(2) as i32) << 16) | ((*pc.add(3) as i32) << 8) | (*pc.add(4) as i32)
    };
    if off < 0 && unsafe { poll_armed(c) } {
        return Exit::new(pc, sp);
    }
    count_branch!(V, off, pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit());
    next!(unsafe { pc.offset(off as isize) }, sp, l, c, t, tos)
}

// ─── Fields (resolved entries only; miss / null / locator → regular arm) ────
//
// The first execution with a resolved entry rewrites the bytecode to the one for
// the field's type (TemplateTable::getfield_or_static, putfield_or_static).

/// TemplateTable::patch_bytecode: later executions of the bytecode at `pc` run
/// `code`. Only the opcode changes, one byte, so other threads see either.
/// SAFETY: `pc` is an opcode of a loaded method.
#[inline(always)]
unsafe fn patch_bytecode(pc: *const u8, code: u8) {
    // Release: after the resolved entry it relies on.
    unsafe { (*(pc as *const std::sync::atomic::AtomicU8)).store(code, std::sync::atomic::Ordering::Release); }
}

fn fast_getfield(ty: ElemType) -> u8 {
    match ty {
        ElemType::Ref => fast::AGETFIELD,
        ElemType::Boolean | ElemType::Byte => fast::BGETFIELD,
        ElemType::Char => fast::CGETFIELD,
        ElemType::Short => fast::SGETFIELD,
        ElemType::Int => fast::IGETFIELD,
        ElemType::Long => fast::LGETFIELD,
        ElemType::Float => fast::FGETFIELD,
        ElemType::Double => fast::DGETFIELD,
    }
}

fn fast_putfield(ty: ElemType) -> u8 {
    match ty {
        ElemType::Ref => fast::APUTFIELD,
        ElemType::Boolean => fast::ZPUTFIELD,
        ElemType::Byte => fast::BPUTFIELD,
        ElemType::Char | ElemType::Short => fast::CPUTFIELD,
        ElemType::Int => fast::IPUTFIELD,
        ElemType::Long => fast::LPUTFIELD,
        ElemType::Float => fast::FPUTFIELD,
        ElemType::Double => fast::DPUTFIELD,
    }
}

/// The entry of a rewritten bytecode whose operand is at `pc + at`. It was
/// resolved before the rewrite; None only if this thread sees the two stores in
/// the other order, which x86 does not allow.
#[inline(always)]
unsafe fn fast_entry(c: *mut Ctx, pc: *const u8, at: usize) -> Option<ResolvedFieldEntry> {
    unsafe {
        debug_assert!(!(*c).cls.is_null());
        // The index was in bounds when the bytecode was rewritten.
        (&*(*c).cls).resolved_fields.get_unchecked(u16_at(pc, at)).get()
    }
}
handler!(op_getfield, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() { bail!(pc, sp); }
    let Some(e) = (&*cls).resolved_fields.get(u16_at(pc, 1)).and_then(|c| c.get()) else { bail!(pc, sp) };
    let obj_ref = rd(sp, 1).as_ref();
    if obj_ref == 0 || guard_on() { bail!(pc, sp); }
    patch_bytecode(pc, fast_getfield(e.field.ty()));
    let val = e.load(obj_ref);
    *sp.sub(1) = val;
    if e.field.is_wide() {
        *sp = val;
        (3, sp.add(1))
    } else {
        (3, sp)
    }
});
handler!(op_putfield, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() { bail!(pc, sp); }
    let Some(e) = (&*cls).resolved_fields.get(u16_at(pc, 1)).and_then(|c| c.get()) else { bail!(pc, sp) };
    if !(&*cls).constant_pool.is_member_linked(u16_at(pc, 1) as u16, PUTFIELD) { bail!(pc, sp) }
    let (value, obj_slot) = if e.field.is_wide() { (rd(sp, 2), sp.sub(3)) } else { (rd(sp, 1), sp.sub(2)) };
    let obj_ref = (*obj_slot).as_ref();
    if obj_ref == 0 || guard_on() { bail!(pc, sp); }
    patch_bytecode(pc, fast_putfield(e.field.ty()));
    e.store(obj_ref, value);
    (3, obj_slot)
});
handler!(op_getstatic, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() { bail!(pc, sp); }
    let Some(e) = (&*cls).resolved_statics.get(u16_at(pc, 1)).and_then(|ao| ao.get()) else { bail!(pc, sp) };
    let slot = e.load();
    *sp = slot;
    if e.tos_state.is_wide() {
        *sp.add(1) = slot;
        (3, sp.add(2))
    } else {
        (3, sp.add(1))
    }
});
handler!(op_putstatic, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() { bail!(pc, sp); }
    let Some(e) = (&*cls).resolved_statics.get(u16_at(pc, 1)).and_then(|ao| ao.get()) else { bail!(pc, sp) };
    if !(&*cls).constant_pool.is_member_linked(u16_at(pc, 1) as u16, PUTSTATIC) { bail!(pc, sp) }
    let s = if e.tos_state.is_wide() { sp.sub(2) } else { sp.sub(1) };
    e.store(*s);
    (3, s)
});
// checkcast of null always succeeds (non-null: regular arm's resolved check).
/// Quickened `_checkcast` / `_instanceof` subtype test (the same check as
/// exec_checkcast's and the main loop's resolved fast path): the CP Class
/// entry is resolved, the receiver is a plain object, and the target's
/// supers are built. `None` = take the regular arm (unresolved, arrays,
/// poisoned header diagnostics).
#[inline(always)]
unsafe fn quick_subtype(c: *mut Ctx, pc: *const u8, obj: u64) -> Option<bool> {
    unsafe {
        let cls = (*c).cls;
        if cls.is_null() { return None; }
        let target_ptr = (*cls).resolved_klass(u16_at(pc, 1))?;
        let kw = (*(obj as *const crate::runtime::types::Oop)).klass.address();
        if kw == crate::runtime::heap::POISONED_KLASS { return None; }
        let recv = kw as *const ClassFile;
        if recv.is_null() { return None; }
        // gen_subtype_check's first test: sub_klass == super_klass succeeds
        // (covers array klasses too, e.g. checkcast [B on a byte[]).
        if recv == target_ptr { return Some(true); }
        if (*recv).is_array_klass { return None; }
        let td = (*target_ptr).super_depth_if_built()?;
        Some((*recv).is_subtype_of(target_ptr, td))
    }
}
handler!(op_checkcast, |pc, sp, l, c, t| {
    let r = rd(sp, 1).as_ref();
    // A failing cast takes the regular arm, which throws ClassCastException.
    if r != 0 && quick_subtype(c, pc, r) != Some(true) { bail!(pc, sp); }
    (3, sp)
});

// new (HotSpot TemplateTable::_new): a resolved klass whose instance size
// is known is allocated in the TLAB. The regular loop's allocation-boundary
// safepoint poll runs first, so an armed poll (or a pending async
// exception) bails, as does a klass that isn't resolved and initialized or a
// heap that needs a collection.
handler!(op_new, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    if cls.is_null() || poll_armed(c) { bail!(pc, sp); }
    let Some(k) = (*cls).resolved_klass(u16_at(pc, 1)).and_then(|k| (*k).initialized()) else { bail!(pc, sp) };
    let Some(r) = (&mut *(*c).jvm).new_instance_fast(k) else { bail!(pc, sp) };
    *sp = Slot::obj_ref(r);
    (3, sp.add(1))
});
// newarray / anewarray (HotSpot InterpreterRuntime::newarray, anewarray):
// like `new`, for a resolved element klass whose array klass is known. A
// size that isn't allowed takes the regular loop, which throws.
handler!(op_newarray, |pc, sp, l, c, t| {
    let n = rd(sp, 1).as_int();
    if !crate::runtime::types::is_array_length(n) || poll_armed(c) { bail!(pc, sp); }
    let jvm = &mut *(*c).jvm;
    let klass = vm!(jvm, heap).type_array_klass(*pc.add(1));
    let Some(k) = klass.get() else { bail!(pc, sp) };
    let Some(r) = jvm.new_array_fast(k, n as usize) else { bail!(pc, sp) };
    *sp.sub(1) = Slot::obj_ref(r);
    (2, sp)
});
handler!(op_anewarray, |pc, sp, l, c, t| {
    let cls = (*c).cls;
    let n = rd(sp, 1).as_int();
    if !crate::runtime::types::is_array_length(n) || cls.is_null() || poll_armed(c) { bail!(pc, sp); }
    let Some(e) = (*cls).resolved_klass(u16_at(pc, 1)) else { bail!(pc, sp) };
    let k = (*e).array_klass.load(std::sync::atomic::Ordering::Acquire);
    if k.is_null() { bail!(pc, sp); }
    let Some(r) = (&mut *(*c).jvm).new_array_fast(&*k, n as usize) else { bail!(pc, sp) };
    *sp.sub(1) = Slot::obj_ref(r);
    (3, sp)
});
// aastore (HotSpot TemplateTable::aastore): null and bounds checks, then a
// null value stores directly and a non-null one after the subtype check
// against the array's element klass. Exceptions and the slow subtype paths
// (arrays as values, supers not built) run in the regular loop.
handler!(op_aastore, |pc, sp, l, c, t| {
    let base = sp.sub(3);
    let Some(e) = elem::<NarrowOop>(*base, *base.add(1)) else { bail!(pc, sp) };
    let v = *base.add(2);
    if !v.is_null() {
        let ak = (*((*base).as_ref() as *const crate::runtime::types::Oop)).klass.as_ptr();
        let vk = (*(v.as_ref() as *const crate::runtime::types::Oop)).klass.as_ptr();
        if ak as usize == crate::runtime::heap::POISONED_KLASS
            || vk as usize == crate::runtime::heap::POISONED_KLASS { bail!(pc, sp); }
        if ak.is_null() || vk.is_null() { bail!(pc, sp); }
        let ek = (*ak).element_klass.load(std::sync::atomic::Ordering::Acquire) as *const ClassFile;
        if ek.is_null() { bail!(pc, sp); }
        if vk != ek {
            if (*vk).is_array_klass || (*vk).super_depth_if_built().is_none() { bail!(pc, sp); }
            let Some(td) = (*ek).super_depth_if_built() else { bail!(pc, sp) };
            if !(*vk).is_subtype_of(ek, td) { bail!(pc, sp); }
        }
    }
    *e = NarrowOop::encode(v.as_ref());
    if !v.is_null() { crate::runtime::cardtable::mark(e); }
    (1, base)
});

// ─── Calls and returns ──────────────────────────────────────────────────────
/// Continue threaded execution in the (new) top frame after a call or return,
/// doing what the regular loop's `reload_frame!` does first: the shutdown
/// poll (handed to the regular loop, which returns the error) and the
/// progress-logging hook.
macro_rules! resume {
    ($c:ident, $t:ident, $f:expr) => {{
        let jvm = &mut *(*$c).jvm;
        if jvm.sync.is_shutdown() { return special(EXIT_RELOAD); }
        #[cfg(feature = "progress-logging")]
        let progress = { jvm.counter = jvm.counter.wrapping_add(64); jvm.counter & 0xFFFFFF == 0 };
        let f: *mut Frame = $f;
        (*$c).frame = f;
        (*$c).cls = (*f).class_ptr;
        let a = (*$c).arena_ptr;
        let npc = (*f).code_ptr.add((*f).pc);
        let nsp = a.add((*f).stack_top);
        let nl = a.add((*f).local_start);
        #[cfg(feature = "progress-logging")]
        if progress { become progress_then_dispatch(npc, nsp, nl, $c, $t, 0, Ft::uninit(), Dt::uninit()) }
        let h = *$t.add(*npc as usize);
        become (h.0)(npc, nsp, nl, $c, $t, 0, Ft::uninit(), Dt::uninit())
    }};
}
/// `resume!` in the top frame.
macro_rules! retarget {
    ($c:ident, $t:ident) => { resume!($c, $t, (*(*$c).jvm).frames.last_mut().unwrap() as *mut Frame) };
}

/// Out-of-line progress hook (`progress-logging`): kept off the handlers' hot
/// paths so that none of them makes a call (and so saves no registers).
#[cfg(feature = "progress-logging")]
#[inline(never)]
#[cold]
unsafe fn progress_then_dispatch(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let jvm = &mut *(*c).jvm;
        let pf = &*((*c).frame as *const Frame);
        jvm.periodic_check(pf);
        let h = *t.add(*pc as usize);
        become (h.0)(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
    }
}

/// Method entry for an already-selected bytecode target (HotSpot's normal
/// entry: overflow check, allocate and zero the non-parameter locals, push the
/// activation, dispatch the first bytecode). The caller's arguments become the
/// callee's first locals in place. Zeroes through `max_stack` like the other
/// frame pushes (a suspended top frame's oop map may name its pending invoke
/// result before it is written). The target isn't synchronized and has a
/// Method*. Falls through at the depth or arena limit.
macro_rules! enter_bytecode {
    ($c:ident, $t:ident, $pc:ident, $sp:ident, $len:expr, $cached:expr, $total:expr) => {{
        let cached: &crate::class_loader::class_file::CachedMethodCode = $cached;
        #[cfg(jit)]
        if COUNT {
            let nmethod = (*cached.method_ptr).compilation.code();
            if !nmethod.is_null() && (*(*$c).jvm).compiled.can_enter(&*nmethod) {
                become enter_compiled($pc, $sp, std::ptr::null_mut(), $c, $t, nmethod as u64, Ft::uninit(), Dt::uninit())
            }
        }
        let jvm = &mut *(*$c).jvm;
        let total: usize = $total;
        let a = (*$c).arena_ptr;
        let local_start = $sp.offset_from(a) as usize - total;
        let local_cap = (cached.max_locals as usize).max(total);
        let stack_start = local_start + local_cap;
        let stack_end = stack_start + (cached.max_stack as usize).max(16);
        if jvm.frames.has_room()
            && stack_end <= jvm.arena.capacity()
        {
            let top = (*$c).frame;
            let f = &mut *top;
            f.pc = $pc.offset_from(f.code_ptr) as usize + $len;
            f.stack_top = local_start;
            jvm.arena.dealloc_to(stack_end);
            // Short store loop, not a memset call (volatile keeps LLVM from
            // turning it back into one).
            let mut p = a.add(local_start + total);
            let e = a.add(stack_start + cached.max_stack as usize);
            while p < e { std::ptr::write_volatile(p, Slot(0)); p = p.add(1); }
            let code = cached.code_ptr;
            (*$c).frame = jvm.frames.push_above(top, Frame::new_with_method(
                cached.method_ptr, code, cached.code_len,
                local_start, local_cap, stack_start, stack_end, cached.class_ptr,
            ));
            (*$c).cls = cached.class_ptr;
            let nsp = a.add(stack_start);
            let nl = a.add(local_start);
            #[cfg(feature = "progress-logging")]
            {
                jvm.counter = jvm.counter.wrapping_add(64);
                if jvm.counter & 0xFFFFFF == 0 { become progress_then_dispatch(code, nsp, nl, $c, $t, 0, Ft::uninit(), Dt::uninit()) }
            }
            #[cfg(jit)]
            if COUNT && (*cached.method_ptr).compilation.invocations.invoked() {
                become notify_policy_of_call(code, nsp, nl, $c, $t, 0, Ft::uninit(), Dt::uninit())
            }
            let h = *$t.add(*code as usize);
            become (h.0)(code, nsp, nl, $c, $t, 0, Ft::uninit(), Dt::uninit())
        }
    }};
}

/// The entry of a synchronized method (HotSpot's zerolocals_synchronized): the
/// activation of `enter_bytecode!`, then lock_method. `target` is its
/// CachedMethodCode; the caller's `pc` and `sp` are at the invoke. At the depth
/// or arena limit the general push throws.
#[inline(never)]
#[rustc_align(64)]
unsafe fn enter_synchronized(pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, t: *const Handler, target: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let cached = &*(target as *const crate::class_loader::class_file::CachedMethodCode);
        let total = (*cached.method_ptr).size_of_parameters();
        #[cfg(jit)]
        if let Some(nmethod) = (*(*c).jvm).count_call(&*cached.method_ptr) {
            become enter_compiled(pc, sp, std::ptr::null_mut(), c, t, nmethod as *const _ as u64, Ft::uninit(), Dt::uninit())
        }
        let f = &mut *(*c).frame;
        f.pc = pc.offset_from(f.code_ptr) as usize + if *pc == 0xb9 { 5 } else { 3 };
        let top = Sp(sp).index((*c).arena_ptr);
        f.stack_top = top;
        let jvm = &mut *(*c).jvm;
        if !jvm.push_linked_frame(cached, total, top) {
            let pushed = if cached.is_static { jvm.pop_args_and_push_frame_cached_static(cached, total) }
                else { jvm.pop_args_and_push_frame_cached(cached, total - 1) };
            if let Err(e) = pushed {
                let exc = jvm.report_to_exception(&e);
                jvm.pending_exception = Some(exc.0);
                return special(EXIT_BREAK);
            }
        }
        if jvm.has_pending() { return special(EXIT_BREAK); }
        retarget!(c, t);
    }
}

/// `enter_bytecode!` for a target whose kind wasn't settled when it was linked.
macro_rules! lean_enter {
    ($c:ident, $t:ident, $pc:ident, $sp:ident, $len:expr, $cached:expr, $total:expr) => {{
        let target: &crate::class_loader::class_file::CachedMethodCode = $cached;
        if !target.is_synchronized && !target.method_ptr.is_null() {
            enter_bytecode!($c, $t, $pc, $sp, $len, target, $total);
        }
    }};
}

/// `resume!` in `$state`, its top-of-stack value in the registers (not yet in
/// memory).
macro_rules! resume_in {
    ($c:ident, $t:ident, $f:expr, $state:ident, $tos:expr, $ft:expr, $dt:expr) => {{
        let jvm = &mut *(*$c).jvm;
        if jvm.sync.is_shutdown() { return special(EXIT_RELOAD); }
        #[cfg(feature = "progress-logging")]
        let progress = { jvm.counter = jvm.counter.wrapping_add(64); jvm.counter & 0xFFFFFF == 0 };
        let f: *mut Frame = $f;
        (*$c).frame = f;
        (*$c).cls = (*f).class_ptr;
        let a = (*$c).arena_ptr;
        let npc = (*f).code_ptr.add((*f).pc);
        let nsp = a.add((*f).stack_top);
        let nl = a.add((*f).local_start);
        #[cfg(feature = "progress-logging")]
        if progress { become progress_then_dispatch_in::<$state>(npc, nsp, nl, $c, $t, $tos, $ft, $dt) }
        let h = *$t.add($state + *npc as usize);
        become (h.0)(npc, nsp, nl, $c, $t, $tos, $ft, $dt)
    }};
}
/// `progress_then_dispatch` resuming in state `STATE`.
#[cfg(feature = "progress-logging")]
#[inline(never)]
#[cold]
unsafe fn progress_then_dispatch_in<const STATE: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let jvm = &mut *(*c).jvm;
        let pf = &*((*c).frame as *const Frame);
        jvm.periodic_check(pf);
        let h = *t.add(STATE + *pc as usize);
        become (h.0)(pc, sp, l, c, t, tos, ft, dt)
    }
}

/// invokevirtual / invokeinterface / invokestatic through the same per-call-
/// site fast paths as the regular hot arms (`hot_invoke*`): pc/sp written
/// back first (return address; the callee pops its arguments off the frame).
/// Handled → continue in the callee. Pending exception → EXIT_BREAK. Fast path
/// declined → EXIT_INVOKE_SLOW: the regular arm's slow path resolves and calls.
macro_rules! invoke_handler {
    ($name:ident, $len:expr, $hot:ident) => {
        #[inline(never)]
        #[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
        unsafe fn $name(pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, t: *const Handler, _tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            unsafe {
                let f = &mut *(*c).frame;
                let code = f.code_ptr;
                let bci = pc.offset_from(code) as usize;
                f.pc = bci + 1;
                f.stack_top = Sp(sp).index((*c).arena_ptr);
                let jvm = &mut *(*c).jvm;
                if jvm.$hot(f, code) {
                    if jvm.has_pending() { return special(EXIT_BREAK); }
                    retarget!(c, t);
                }
                if jvm.has_pending() { return special(EXIT_BREAK); }
                f.pc = bci + 1;
                special(EXIT_INVOKE_SLOW)
            }
        }
    };
}
/// invokevirtual / invokeinterface with the inline-cache check up front
/// (HotSpot: load the receiver klass, compare with the cached klass, jump):
/// a receiver of exactly the linked klass at a `mono_fast` site pushes the
/// cached frame with no further dispatch. Anything else takes the
/// invoke_handler path.
/// The selection (HotSpot: inline-cache check, else the vtable / itable stub)
/// for a non-null receiver: the linked klass hits the site's cached code; any
/// other klass selects through its own vtable (invokevirtual, Object methods;
/// an array klass has java.lang.Object's vtable) or itable (interface methods).
#[inline(always)]
unsafe fn select_virtual(
    r: &crate::class_loader::class_file::ResolvedVirtual,
    oop: *const crate::runtime::types::Oop,
) -> Option<&crate::class_loader::class_file::CachedMethodCode> {
    unsafe {
        if r.mono_fast && (*oop).klass.0 as u64 == r.receiver_klass {
            // SAFETY: mono_fast implies cached_code is Some.
            Some(r.cached_code.unwrap_unchecked())
        } else if r.vtable_slot == JavaThread::PRIVATE_DIRECT_SLOT && !r.is_native {
            // A private method is statically bound (HotSpot is_vfinal: the
            // CP-cache entry's method is called directly after the null check).
            // One of an interface only for the class that was checked to implement it.
            r.cached_code.filter(|_| r.itable.is_none() || (*oop).klass.0 as u64 == r.receiver_klass)
        } else if r.vtable_slot < 0 || r.is_native {
            None
        } else {
            (*oop).klass.get().and_then(|k| {
                let e = match r.itable {
                    Some(ir) => k.itable_slot(ir).and_then(|s| k.vtable.get(s)),
                    None => k.vtable.get(r.vtable_slot as usize).filter(|e|
                        std::sync::Arc::ptr_eq(e.name_symbol(), &r.method_name)
                        && std::sync::Arc::ptr_eq(e.descriptor_symbol(), &r.method_desc)),
                }?;
                // SAFETY: methods stay as long as the VM. The general path links them.
                (*e.0).linked_code_if_there().filter(|c| !c.may_be_intrinsic)
            })
        }
    }
}

macro_rules! ic_invoke_handler {
    ($name:ident, $cold:ident, $slow:ident, $len:expr, $hot:ident) => {
        invoke_handler!($slow, $len, $hot);
        /// Hot path: select, then enter the target in place. Every other case
        /// tail-calls the cold handler, so this one makes no calls.
        #[inline(never)]
        #[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
        unsafe fn $name<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            unsafe {
                let cls = (*c).cls;
                if !cls.is_null() {
                    if let Some(r) = (&*cls).resolved_virtuals.get(u16_at(pc, 1)).and_then(|a| a.get()) {
                        let recv = (*sp.sub(r.arg_count + 1)).as_ref();
                        if recv != 0 {
                            if let Some(cached) = select_virtual(r, recv as *const crate::runtime::types::Oop) {
                                lean_enter!(c, t, pc, sp, $len, cached, r.arg_count + 1);
                                if cached.is_synchronized && !cached.method_ptr.is_null() {
                                    become enter_synchronized(pc, sp, l, c, t, cached as *const _ as u64, Ft::uninit(), Dt::uninit())
                                }
                            }
                        }
                    }
                }
                become $cold(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
            }
        }
        #[inline(never)]
        unsafe fn $cold(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            unsafe {
                let cls = (*c).cls;
                if !cls.is_null() {
                    if let Some(r) = (&*cls).resolved_virtuals.get(u16_at(pc, 1)).and_then(|a| a.get()) {
                        let recv = (*sp.sub(r.arg_count + 1)).as_ref();
                        if recv != 0 {
                            if let Some(cached) = select_virtual(r, recv as *const crate::runtime::types::Oop) {
                                let f = &mut *(*c).frame;
                                f.pc = pc.offset_from(f.code_ptr) as usize + $len;
                                let top = Sp(sp).index((*c).arena_ptr);
                                f.stack_top = top;
                                let jvm = &mut *(*c).jvm;
                                if jvm.push_linked_frame(cached, r.arg_count + 1, top) {
                                    retarget!(c, t);
                                }
                                if let Err(e) = jvm.pop_args_and_push_frame_cached(cached, r.arg_count) {
                                    let exc = jvm.report_to_exception(&e);
                                    jvm.pending_exception = Some(exc.0);
                                    return special(EXIT_BREAK);
                                }
                                if jvm.has_pending() { return special(EXIT_BREAK); }
                                retarget!(c, t);
                            }
                        }
                    }
                }
                become $slow(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
            }
        }
    };
}
ic_invoke_handler!(op_invokevirtual, op_invokevirtual_cold, op_invokevirtual_slow, 3, hot_invokevirtual);
ic_invoke_handler!(op_invokeinterface, op_invokeinterface_cold, op_invokeinterface_slow, 5, hot_invokeinterface);
invoke_handler!(op_invokestatic_cold, 3, hot_invokestatic);

/// invokestatic: a resolved bytecode target whose holder is initialized
/// (HotSpot resolves a static call site only once its class is initialized)
/// is entered in place; everything else takes the general path.
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_invokestatic<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let cls = (*c).cls;
        if !cls.is_null() {
            if let Some(e) = (&*cls).resolved_methods.get(u16_at(pc, 1)).and_then(|a| a.get()) {
                if e.entry == MethodEntry::Static {
                    let cached = e.cached_code.unwrap_unchecked();
                    if (*cached.class_ptr).is_fully_initialized() {
                        enter_bytecode!(c, t, pc, sp, 3, cached, e.arg_slots as usize);
                    }
                } else if e.entry == MethodEntry::StaticSynchronized {
                    let cached = e.cached_code.unwrap_unchecked();
                    if (*cached.class_ptr).is_fully_initialized() {
                        become enter_synchronized(pc, sp, l, c, t, cached as *const _ as u64, Ft::uninit(), Dt::uninit())
                    }
                }
                if e.mh_link == crate::class_loader::class_file::MH_LINK_NONE && (e.intrinsic_id != 0 || e.is_native) {
                    become op_invokestatic_entry(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
                }
            }
        }
        become op_invokestatic_cold(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
    }
}

/// A resolved static intrinsic or native (HotSpot: the method's intrinsic
/// or native entry): it runs on the caller's operand stack and execution
/// continues at the next bytecode. A native that left other frames on top
/// continues in the top frame; an intrinsic declining its arguments takes the
/// regular call.
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_invokestatic_entry(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let f = (*c).frame;
        let bci = pc.offset_from((*f).code_ptr) as usize;
        (*f).pc = bci + 3;
        (*f).stack_top = Sp(sp).index((*c).arena_ptr);
        let jvm = &mut *(*c).jvm;
        let e = (&*(*c).cls).resolved_methods.get(u16_at(pc, 1)).and_then(|a| a.get()).unwrap_unchecked();
        let r = if e.intrinsic_id != 0 {
            match jvm.call_static_intrinsic(e.intrinsic_id) {
                Ok(Some(())) => Ok(()),
                Ok(None) => { (*f).pc = bci; become op_invokestatic_cold(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit()) }
                Err(err) => Err(err),
            }
        } else {
            jvm.call_native_linked(&e.native_link, true, &e.declaring_class, &e.method_name, &e.method_desc)
        };
        if let Err(err) = r {
            let exc = jvm.report_to_exception(&err);
            jvm.pending_exception = Some(exc.0);
        }
        if jvm.has_pending() { return special(EXIT_BREAK); }
        if jvm.frames.last_mut().map_or(std::ptr::null_mut(), |t| t as *mut Frame) != f {
            retarget!(c, t);
        }
        let nsp = (*c).arena_ptr.add((*f).stack_top);
        next!(pc.add(3), nsp, l, c, t, tos)
    }
}

/// invokespecial (HotSpot TemplateTable::invokespecial): a direct call to
/// the site's resolved method after a receiver null check. A plain bytecode
/// target is entered in place, a synchronized one by enter_synchronized; at
/// the frame-stack/arena limits it takes the cold frame push. Natives,
/// unresolved sites and a null receiver (NPE) go to the regular loop.
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_invokespecial<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let cls = (*c).cls;
        if !cls.is_null() {
            if let Some(e) = (&*cls).resolved_methods.get(u16_at(pc, 1)).and_then(|a| a.get()) {
                if e.entry == MethodEntry::Receiver {
                    let total = e.arg_slots as usize + 1;
                    if (*sp.sub(total)).as_ref() != 0 {
                        enter_bytecode!(c, t, pc, sp, 3, e.cached_code.unwrap_unchecked(), total);
                    }
                } else if e.entry == MethodEntry::ReceiverSynchronized
                    && (*sp.sub(e.arg_slots as usize + 1)).as_ref() != 0
                {
                    let cached = e.cached_code.unwrap_unchecked();
                    become enter_synchronized(pc, sp, l, c, t, cached as *const _ as u64, Ft::uninit(), Dt::uninit())
                }
                become op_invokespecial_cold(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
            }
        }
        Exit::new(pc, sp)
    }
}

// ─── Switches ───────────────────────────────────────────────────────────────
#[inline(always)]
unsafe fn i32_be(p: *const u8) -> i32 {
    unsafe { i32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]) }
}
/// The 4-byte-aligned operand area of a switch at `pc` (alignment is
/// relative to the start of the method's code).
#[inline(always)]
unsafe fn switch_operands(c: *mut Ctx, pc: *const u8) -> *const u8 {
    unsafe {
        let code = (*(*c).frame).code_ptr;
        let bci = pc.offset_from(code) as usize;
        code.add((bci + 4) & !3)
    }
}
/// Jump to `pc + off` (a switch target); a backward target with the poll
/// armed runs the switch in the regular loop, whose branch safepoint polls.
macro_rules! switch_jump {
    ($pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident, $tos:ident, $off:expr) => {{
        let off: i32 = $off;
        if off < 0 && unsafe { poll_armed($c) } {
            return Exit::new($pc, $sp);
        }
        count_branch!(V, off, $pc, unsafe { $sp.sub(1) }, $l, $c, $t, $tos, Ft::uninit(), Dt::uninit());
        next!(unsafe { $pc.offset(off as isize) }, unsafe { $sp.sub(1) }, $l, $c, $t, $tos)
    }};
}
/// tableswitch (HotSpot TemplateTable::tableswitch).
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_tableswitch<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    let off = unsafe {
        let p = switch_operands(c, pc);
        let key = rd(sp, 1).as_int();
        let (lo, hi) = (i32_be(p.add(4)), i32_be(p.add(8)));
        if key < lo || key > hi { i32_be(p) } else { i32_be(p.add(12 + 4 * (key as i64 - lo as i64) as usize)) }
    };
    switch_jump!(pc, sp, l, c, t, tos, off)
}
/// lookupswitch (HotSpot TemplateTable::fast_linearswitch below
/// BinarySwitchThreshold pairs, fast_binaryswitch from there; the pairs
/// are sorted by match value, JVMS 4.10.1.9).
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_lookupswitch<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    const BINARY_SWITCH_THRESHOLD: usize = 5;
    let off = unsafe {
        let p = switch_operands(c, pc);
        let key = rd(sp, 1).as_int();
        let n = i32_be(p.add(4)) as usize;
        let pairs = p.add(8);
        let mut found = i32_be(p);
        if n < BINARY_SWITCH_THRESHOLD {
            for i in 0..n {
                if i32_be(pairs.add(8 * i)) == key { found = i32_be(pairs.add(8 * i + 4)); break; }
            }
        } else {
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let m = i32_be(pairs.add(8 * mid));
                if m == key { found = i32_be(pairs.add(8 * mid + 4)); break; }
                if m < key { lo = mid + 1; } else { hi = mid; }
            }
        }
        found
    };
    switch_jump!(pc, sp, l, c, t, tos, off)
}

/// invokedynamic (HotSpot TemplateTable::invokedynamic): a linked call site enters its
/// adapter in place, with the appendix behind the arguments. An unlinked site, or an
/// adapter lean_enter declines, runs in the regular loop.
#[inline(never)]
#[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
unsafe fn op_invokedynamic<const COUNT: bool>(pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, t: *const Handler, _tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        if let Some(site) = (*c).cls.as_ref().and_then(|class| class.resolved_indy.get(u16_at(pc, 3))?.get()?.linked()) {
            if site.appendix != 0 && (sp.offset_from((*c).arena_ptr) as usize) < (&*(*c).jvm).arena.capacity() {
                *sp = Slot::obj_ref(site.appendix);
                let sp = sp.add(1);
                lean_enter!(c, t, pc, sp, 5, &site.code, site.arg_slots + 1);
            }
        }
        Exit::new(pc, sp)
    }
}

/// The resolved targets op_invokespecial doesn't enter in place.
#[inline(never)]
unsafe fn op_invokespecial_cold(pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, t: *const Handler, _tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let e = (&*(*c).cls).resolved_methods.get(u16_at(pc, 1)).and_then(|a| a.get()).unwrap_unchecked();
        let cached = match &e.cached_code {
            Some(cached) if !e.is_native && e.intrinsic_id == 0
                && e.mh_link == crate::class_loader::class_file::MH_LINK_NONE
                && !cached.is_static && (*sp.sub(e.arg_slots as usize + 1)).as_ref() != 0 => cached,
            _ => return Exit::new(pc, sp),
        };
        let f = &mut *(*c).frame;
        f.pc = pc.offset_from(f.code_ptr) as usize + 3;
        f.stack_top = Sp(sp).index((*c).arena_ptr);
        let jvm = &mut *(*c).jvm;
        if let Err(e) = jvm.pop_args_and_push_frame_cached(cached, e.arg_slots as usize) {
            let exc = jvm.report_to_exception(&e);
            jvm.pending_exception = Some(exc.0);
            return special(EXIT_BREAK);
        }
        if jvm.has_pending() { return special(EXIT_BREAK); }
        retarget!(c, t);
    }
}

pub(crate) static RETTRACE_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// The return of a synchronized method (remove_activation's unlock_object):
/// unlock, then run the return again with nothing left to unlock. Bails if the
/// thread doesn't own the monitor.
#[inline(never)]
unsafe fn unlock_and_return<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let f = &mut *(*c).frame;
        if !(&mut *(*c).jvm).monitor_exit(f.sync_obj_ref) {
            return Exit::new(pc, write_back::<IN>(sp, tos, ft, dt));
        }
        f.sync_obj_ref = 0;
        let h = *t.add(IN + *pc as usize);
        become (h.0)(pc, sp, l, c, t, tos, ft, dt)
    }
}

/// Returns: the regular `do_return!` minus its rare cases, which bail —
/// JVMCRAFT_RETTRACE, and returning below `min_frames` (the regular loop
/// returns to its Rust caller).
macro_rules! return_handler {
    ($name:ident, $state:ident, $slots:expr) => { return_handler!($name, $state, $slots, |_f, tos| tos); };
    // `$result`: what the method returns, of what it has in `tos`.
    ($name:ident, $state:ident, $slots:expr, |$f:ident, $tos:ident| $result:expr) => {
        /// `IN` is V (the result is in memory) or the result's state.
        #[inline(never)]
        #[rustc_align(64)] // cache-line aligned, like HotSpot's CodeEntryAlignment
        unsafe fn $name<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
            unsafe {
                let jvm = &mut *(*c).jvm;
                let f = &mut *(*c).frame;
                if jvm.frames.len() <= (*c).min_frames.max(1) || (*c).rettrace {
                    return Exit::new(pc, write_back::<IN>(sp, tos, ft, dt));
                }
                if f.sync_obj_ref != 0 {
                    become unlock_and_return::<IN>(pc, sp, l, c, t, tos, ft, dt)
                }
                let (tos, ft, dt) = if IN != V { (tos, ft, dt) } else {
                    match $state {
                        V => (0, Ft::uninit(), Dt::uninit()),
                        F => (0, Ft::new(rd(sp, $slots).as_float()), Dt::uninit()),
                        D => (0, Ft::uninit(), Dt::new(rd(sp, $slots).as_double())),
                        _ => (rd(sp, $slots).0, Ft::uninit(), Dt::uninit()),
                    }
                };
                let tos = { let ($f, $tos) = (&*f, tos); $result };
                // At least two frames (checked above): the caller is the one below.
                let caller = (f as *mut Frame).sub(1);
                jvm.frames.pop_discard();
                jvm.arena.dealloc_to((*caller).stack_end);
                jvm.assert_arena_invariant("threaded return exit");
                // The result stays in its register: the caller resumes in its
                // state (HotSpot's return entry dispatches the next bytecode in
                // the result's tos state).
                resume_in!(c, t, caller, $state, tos, ft, dt);
            }
        }
    };
}
return_handler!(op_ireturn, T, 1, |f, tos| Slot::int(f.narrow(Slot(tos).as_int())).0);
return_handler!(op_lreturn, W, 2);
return_handler!(op_freturn, F, 1);
return_handler!(op_dreturn, D, 2);
return_handler!(op_areturn, T, 1);
return_handler!(op_return, V, 0);

/// TemplateTable::_return of `_return_register_finalizer`. The regular arm registers it.
#[inline(never)]
#[rustc_align(64)]
unsafe fn op_return_register_finalizer(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        if has_finalizer((*l).as_ref()) { return Exit::new(pc, sp); }
        become op_return::<V>(pc, sp, l, c, t, tos, ft, dt)
    }
}

// ─── Top-of-stack caching (HotSpot tos states) ──────────────────────────────
// Where the top of the operand stack is, by the state a handler is entered in:
//   V (vtos): all of it is in memory; `tos`, `ft` and `dt` are meaningless.
//   T (itos, atos): the top slot, an int or a reference, is in `tos`, exactly
//      the bits it would have in memory.
//   W (ltos): the top two slots, a long, are in `tos`.
//   F (ftos): the top slot, a float, is in `ft`, a floating-point register.
//   D (dtos): the top two slots, a double, are in `dt`, likewise.
// In all but V, memory holds the slots below the value and `sp` points one past
// them. A long or double written back goes to the lower of its two slots;
// nothing reads the upper one.
//
// The dispatch table has 256 entries for each state. Every opcode without a
// variant for a state has `spill` as its entry there: it writes the value back
// and runs the V handler, so every bail / exit / call still starts from a
// fully written-back stack.

const V: usize = 0;
const T: usize = 256;
const W: usize = 512;
const F: usize = 768;
const D: usize = 1024;

/// Store a float in a slot from its own register (push_f), the upper half zero.
#[inline(always)]
unsafe fn put_float(p: *mut Slot, v: f32) {
    unsafe {
        *(p as *mut f32) = v;
        *(p as *mut u32).add(1) = 0;
    }
}

/// Write the value held in state `IN` back to memory: the new stack top.
#[inline(always)]
unsafe fn write_back<const IN: usize>(sp: *mut Slot, tos: u64, ft: Ft, dt: Dt) -> *mut Slot {
    unsafe {
        match IN {
            V => sp,
            T => { *sp = Slot(tos); sp.add(1) }
            W => { *sp = Slot(tos); sp.add(2) }
            F => { put_float(sp, ft.assume_init()); sp.add(1) }
            _ => { *sp = Slot::double(dt.assume_init()); sp.add(2) }
        }
    }
}

/// Tail-dispatch in state `$state`, with all the registers.
macro_rules! next_in {
    ($state:expr, $pc:expr, $sp:expr, $l:ident, $c:ident, $t:ident, $tos:expr, $ft:expr, $dt:expr) => {{
        let npc: *const u8 = $pc;
        let nsp: *mut Slot = $sp;
        let (ntos, nft, ndt): (u64, Ft, Dt) = ($tos, $ft, $dt);
        let h = unsafe { *$t.add($state + *npc as usize) };
        unsafe { become (h.0)(npc, nsp, $l, $c, $t, ntos, nft, ndt) }
    }};
}

/// Run compiled code for the interpreter frame `$f`, whose operand stack then ends at
/// `$sp`, on arguments at `$args`, and go on at `$next` with the result in its register.
#[cfg(jit)]
macro_rules! run_compiled {
    ($nmethod:expr, $f:expr, $sp:expr, $args:expr, $next:expr, $c:ident, $t:ident) => {{
        use crate::compiler::{ci::signature::BasicType, code::nmethod::Nmethod};
        let nmethod: &Nmethod = $nmethod;
        let (f, sp, next): (&mut Frame, *mut Slot, *const u8) = ($f, $sp, $next);
        f.stack_top = Sp(sp).index((*$c).arena_ptr);
        let l = (*$c).arena_ptr.add(f.local_start);
        let bits = nmethod.call($args, (*$c).jvm);
        if (*(*$c).jvm).has_pending() { return special(EXIT_BREAK); }
        match nmethod.result {
            BasicType::Void => next_in!(V, next, sp, l, $c, $t, 0, Ft::uninit(), Dt::uninit()),
            BasicType::Int => next_in!(T, next, sp, l, $c, $t, bits as u32 as u64, Ft::uninit(), Dt::uninit()),
            BasicType::Object => next_in!(T, next, sp, l, $c, $t, bits, Ft::uninit(), Dt::uninit()),
            BasicType::Long => next_in!(W, next, sp, l, $c, $t, bits, Ft::uninit(), Dt::uninit()),
            BasicType::Float => next_in!(F, next, sp, l, $c, $t, 0, Ft::new(f32::from_bits(bits as u32)), Dt::uninit()),
            BasicType::Double => next_in!(D, next, sp, l, $c, $t, 0, Ft::uninit(), Dt::new(f64::from_bits(bits))),
        }
    }};
}

/// A call to a method with compiled code (Method::from_interpreted_entry is its
/// i2c adapter then). `nmethod` is an Nmethod; `pc` and `sp` are at the invoke.
#[cfg(jit)]
#[inline(never)]
#[rustc_align(64)]
unsafe fn enter_compiled(pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, t: *const Handler, nmethod: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let nmethod = &*(nmethod as *const crate::compiler::code::nmethod::Nmethod);
        let next = pc.add(if matches!(*pc, 0xb9 | 0xba) { 5 } else { 3 });
        let f = &mut *(*c).frame;
        f.pc = next.offset_from(f.code_ptr) as usize;
        if !(*(*c).jvm).has_room_for_compiled() { become throw_stack_overflow(pc, sp, std::ptr::null_mut(), c, t, 0, Ft::uninit(), Dt::uninit()) }
        let args = sp.sub(nmethod.size_of_parameters);
        run_compiled!(nmethod, f, args, args, next, c, t)
    }
}

#[cfg(jit)]
#[inline(never)]
#[cold]
unsafe fn throw_stack_overflow(_pc: *const u8, sp: *mut Slot, _l: *mut Slot, c: *mut Ctx, _t: *const Handler, _tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        (*(*c).frame).stack_top = Sp(sp).index((*c).arena_ptr);
        let jvm = &mut *(*c).jvm;
        jvm.pending_exception = Some(jvm.alloc_exception("java/lang/StackOverflowError").0);
        special(EXIT_BREAK)
    }
}

/// `notify_policy` in a method just entered. If it is compiled when that returns,
/// run the compiled code instead.
#[cfg(jit)]
#[inline(never)]
#[cold]
unsafe fn notify_policy_of_call(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let jvm = &mut *(*c).jvm;
        let frame = (*c).frame;
        let method = &*(*frame).method_ptr();
        if let Some(broker) = &vm!(jvm, compile_broker) { crate::compiler::policy::invocation_event(broker, method); }
        let Some(nmethod) = method.compilation.code().as_ref().filter(|nmethod| jvm.compiled.can_enter(nmethod)) else {
            next_in!(V, pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
        };
        let caller = &mut *frame.sub(1);
        jvm.frames.pop_discard();
        jvm.arena.dealloc_to(caller.stack_end);
        (*c).frame = caller;
        (*c).cls = caller.class_ptr;
        let next = caller.code_ptr.add(caller.pc);
        run_compiled!(nmethod, caller, l, l, next, c, t)
    }
}

/// InterpreterRuntime::frequency_counter_overflow: tell the compilation policy
/// about the running method, then go on with the bytecode at `pc`, in compiled code if
/// it has some for the loop there.
#[cfg(jit)]
#[inline(never)]
#[cold]
unsafe fn notify_policy<const STATE: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let (jvm, frame) = (&mut *(*c).jvm, &*(*c).frame);
        if let (Some(broker), Some(method)) = (&vm!(jvm, compile_broker), frame.method_ptr().as_ref()) {
            let nmethod = crate::compiler::policy::back_branch_event(broker, method, pc.offset_from(frame.code_ptr) as usize);
            // The next call could enter it.
            if let Some(nmethod) = method.compilation.code().as_ref() { jvm.compiled.missed_in_loop(nmethod); }
            if let Some(nmethod) = nmethod.filter(|nmethod| STATE == V && jvm.has_room_for_compiled() && jvm.native_stack.has_room_for_osr() && jvm.compiled.can_enter_osr(nmethod)) {
                become replace_on_stack(pc, sp, l, c, t, nmethod as *const _ as u64, ft, dt)
            }
        }
        next_in!(STATE, pc, sp, l, c, t, tos, ft, dt)
    }
}

/// On-stack replacement: the compiled code `nmethod` takes over from the interpreted
/// frame, in a loop and with nothing on the operand stack.
#[cfg(jit)]
#[inline(never)]
#[cold]
unsafe fn replace_on_stack(_pc: *const u8, _sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, nmethod: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let nmethod = &*(nmethod as *const crate::compiler::code::nmethod::Nmethod);
        let (jvm, frame) = (&mut *(*c).jvm, (*c).frame);
        // SharedRuntime::OSR_migration_begin. The locals stay where they are: the code
        // reads them before anything else can use the place. The object that a
        // synchronized method locks goes behind them, on the operand stack.
        let max_locals = (*nmethod.method).get_code().expect("a method with code").get_max_locals() as usize;
        *l.add(max_locals) = Slot((*frame).sync_obj_ref);
        let buffer = Slot(l as u64);
        let is_first = jvm.frames.len() <= (*c).min_frames.max(1);
        jvm.frames.pop_discard();
        jvm.arena.dealloc_to(jvm.frames.last().map_or(0, |f| f.stack_end));
        if is_first {
            // Its caller is Rust code (`do_return!`).
            let bits = nmethod.call(&buffer, jvm);
            if jvm.has_pending() { return special(EXIT_BREAK); }
            if !jvm.frames.is_empty() { jvm.push_result(nmethod, bits); }
            (*c).result = (nmethod.result.size() > 0).then(|| nmethod.result_slot(bits));
            return special(EXIT_RETURNED);
        }
        let caller = &mut *frame.sub(1);
        (*c).frame = caller;
        (*c).cls = caller.class_ptr;
        let (sp, next) = ((*c).arena_ptr.add(caller.stack_top), caller.code_ptr.add(caller.pc));
        run_compiled!(nmethod, caller, sp, &buffer, next, c, t)
    }
}

/// Leave a handler in a state: `$r` is (len, sp) for V, (len, sp, value) for
/// the others.
macro_rules! leave {
    (V, $pc:ident, $r:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let (len, nsp): (usize, *mut Slot) = $r;
        next_in!(V, unsafe { $pc.add(len) }, nsp, $l, $c, $t, $tos, Ft::uninit(), Dt::uninit())
    }};
    (F, $pc:ident, $r:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let (len, nsp, v): (usize, *mut Slot, f32) = $r;
        next_in!(F, unsafe { $pc.add(len) }, nsp, $l, $c, $t, $tos, Ft::new(v), Dt::uninit())
    }};
    (D, $pc:ident, $r:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let (len, nsp, v): (usize, *mut Slot, f64) = $r;
        next_in!(D, unsafe { $pc.add(len) }, nsp, $l, $c, $t, $tos, Ft::uninit(), Dt::new(v))
    }};
    ($state:ident, $pc:ident, $r:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let (len, nsp, v): (usize, *mut Slot, u64) = $r;
        next_in!($state, unsafe { $pc.add(len) }, nsp, $l, $c, $t, v, Ft::uninit(), Dt::uninit())
    }};
}

/// The value a handler entered in a state holds.
macro_rules! held {
    (V, $tos:ident, $ft:ident, $dt:ident) => { () };
    (F, $tos:ident, $ft:ident, $dt:ident) => { $ft.assume_init() };
    (D, $tos:ident, $ft:ident, $dt:ident) => { $dt.assume_init() };
    ($state:ident, $tos:ident, $ft:ident, $dt:ident) => { $tos };
}
/// A state's value as a stack slot, and back.
macro_rules! to_slot {
    (F, $v:expr) => { Slot::float($v) };
    (D, $v:expr) => { Slot::double($v) };
    ($state:ident, $v:expr) => { Slot($v) };
}
macro_rules! from_slot {
    (F, $s:expr) => { $s.as_float() };
    (D, $s:expr) => { $s.as_double() };
    ($state:ident, $s:expr) => { $s.0 };
}

/// Bail from a state other than V: write the value back first.
macro_rules! bail_in {
    (T, $pc:ident, $sp:ident, $v:ident) => { bail_in!(@ 1, Slot($v), $pc, $sp) };
    (F, $pc:ident, $sp:ident, $v:ident) => { bail_in!(@ 1, Slot::float($v), $pc, $sp) };
    (W, $pc:ident, $sp:ident, $v:ident) => { bail_in!(@ 2, Slot($v), $pc, $sp) };
    (D, $pc:ident, $sp:ident, $v:ident) => { bail_in!(@ 2, Slot::double($v), $pc, $sp) };
    (@ $n:expr, $slot:expr, $pc:ident, $sp:ident) => {{
        unsafe { *$sp = $slot; }
        return Exit::new($pc, unsafe { $sp.add($n) })
    }};
}
macro_rules! bail_t {
    ($pc:ident, $sp:ident, $tos:ident) => { bail_in!(T, $pc, $sp, $tos) };
}

/// Entry in state `IN` of every opcode without a variant for it: write the value
/// back, then jump straight (direct, not through the table) into the opcode's V
/// handler.
#[inline(never)]
#[rustc_align(64)]
unsafe fn spill<const IN: usize, const OP: usize, const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let sp = write_back::<IN>(sp, tos, ft, dt);
        become (VTable::<COUNT>::HANDLERS[OP].0)(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit())
    }
}

/// A handler entered in one state, with its value, that leaves in another:
/// body → (len, sp) for V, (len, sp, value) for the others.
macro_rules! cached {
    ($name:ident, $in:ident => $out:ident, |$pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident, $v:ident| $body:block) => {
        #[inline(never)]
        #[rustc_align(64)]
        #[allow(unused_variables, clippy::let_unit_value)]
        unsafe fn $name($pc: *const u8, $sp: *mut Slot, $l: *mut Slot, $c: *mut Ctx, $t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
            let $v = unsafe { held!($in, tos, ft, dt) };
            let r = unsafe { $body };
            leave!($out, $pc, r, $l, $c, $t, tos)
        }
    };
}
macro_rules! vt {
    ($name:ident, |$pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident| $body:block) => {
        cached!($name, V => T, |$pc, $sp, $l, $c, $t, none| $body);
    };
}
macro_rules! tt {
    ($name:ident, |$pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident, $tos:ident| $body:block) => {
        cached!($name, T => T, |$pc, $sp, $l, $c, $t, $tos| $body);
    };
}
macro_rules! tv {
    ($name:ident, |$pc:ident, $sp:ident, $l:ident, $c:ident, $t:ident, $tos:ident| $body:block) => {
        cached!($name, T => V, |$pc, $sp, $l, $c, $t, $tos| $body);
    };
}

/// A bytecode that only pushes a value: from any state (what it holds is written
/// back first) to the value's.
macro_rules! producer {
    ($name:ident, $out:ident, $len:expr, |$pc:ident, $l:ident, $c:ident| $val:expr) => {
        #[inline(never)]
        #[rustc_align(64)]
        unsafe fn $name<const IN: usize>($pc: *const u8, sp: *mut Slot, $l: *mut Slot, $c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
            let v = unsafe { $val };
            let nsp = unsafe { write_back::<IN>(sp, tos, ft, dt) };
            leave!($out, $pc, ($len, nsp, v), $l, $c, t, tos)
        }
    };
}
producer!(aconst_null, T, 1, |pc, l, c| 0);
producer!(iconst_m1, T, 1, |pc, l, c| Slot::int(-1).0);
producer!(iconst_0, T, 1, |pc, l, c| Slot::int(0).0);
producer!(iconst_1, T, 1, |pc, l, c| Slot::int(1).0);
producer!(iconst_2, T, 1, |pc, l, c| Slot::int(2).0);
producer!(iconst_3, T, 1, |pc, l, c| Slot::int(3).0);
producer!(iconst_4, T, 1, |pc, l, c| Slot::int(4).0);
producer!(iconst_5, T, 1, |pc, l, c| Slot::int(5).0);
producer!(lconst_0, W, 1, |pc, l, c| 0);
producer!(lconst_1, W, 1, |pc, l, c| 1);
producer!(fconst_0, F, 1, |pc, l, c| 0.0);
producer!(fconst_1, F, 1, |pc, l, c| 1.0);
producer!(fconst_2, F, 1, |pc, l, c| 2.0);
producer!(dconst_0, D, 1, |pc, l, c| 0.0);
producer!(dconst_1, D, 1, |pc, l, c| 1.0);
producer!(bipush, T, 2, |pc, l, c| Slot::int(u8_at(pc, 1) as i8 as i32).0);
producer!(sipush, T, 3, |pc, l, c| Slot::int(i16_at(pc, 1) as i32).0);
macro_rules! loads {
    ($out:ident, $n:ident, $n0:ident, $n1:ident, $n2:ident, $n3:ident) => {
        producer!($n, $out, 2, |pc, l, c| from_slot!($out, (*l.add(u8_at(pc, 1) as usize))));
        producer!($n0, $out, 1, |pc, l, c| from_slot!($out, (*l)));
        producer!($n1, $out, 1, |pc, l, c| from_slot!($out, (*l.add(1))));
        producer!($n2, $out, 1, |pc, l, c| from_slot!($out, (*l.add(2))));
        producer!($n3, $out, 1, |pc, l, c| from_slot!($out, (*l.add(3))));
    };
}
loads!(T, xload, xload_0, xload_1, xload_2, xload_3); // iload, aload
loads!(W, lload, lload_0, lload_1, lload_2, lload_3);
loads!(F, fload, fload_0, fload_1, fload_2, fload_3);
loads!(D, dload, dload_0, dload_1, dload_2, dload_3);

/// ldc of a resolved constant (others: regular arm).
#[inline(never)]
#[rustc_align(64)]
unsafe fn ldc<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let nsp = write_back::<IN>(sp, tos, ft, dt);
        let cls = (*c).cls;
        if cls.is_null() { return Exit::new(pc, nsp); }
        let cls = &*cls;
        let index = u8_at(pc, 1) as usize;
        let (Some(&tag), Some(&value)) = (cls.constant_pool.tags.get(index), cls.constant_pool.values.get(index)) else {
            return Exit::new(pc, nsp);
        };
        if tag == 4 {
            leave!(F, pc, (2, nsp, f32::from_bits(value as u32)), l, c, t, tos)
        }
        if tag == 3 {
            leave!(T, pc, (2, nsp, value as u32 as u64), l, c, t, tos)
        }
        become ldc_reference(pc, nsp, l, c, t, tos, Ft::uninit(), Dt::uninit())
    }
}
// Out of `ldc`, whose number cases then need no saved registers.
vt!(ldc_reference, |pc, sp, l, c, t| {
    match (&*(*c).cls).ldc_resolved_reference(u8_at(pc, 1) as usize) {
        Some(r) => (2, sp, Slot::obj_ref(r).0),
        None => bail!(pc, sp),
    }
});
/// ldc2_w of a long or double (a dynamic constant: regular arm).
#[inline(never)]
#[rustc_align(64)]
unsafe fn ldc2_w<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let nsp = write_back::<IN>(sp, tos, ft, dt);
        let cls = &*(*c).cls;
        let index = u16_at(pc, 1);
        let (Some(&tag), Some(&value)) = (cls.constant_pool.tags.get(index), cls.constant_pool.values.get(index)) else {
            return Exit::new(pc, nsp);
        };
        match tag {
            6 => leave!(D, pc, (3, nsp, f64::from_bits(value)), l, c, t, tos),
            5 => leave!(W, pc, (3, nsp, value), l, c, t, tos),
            _ => Exit::new(pc, nsp),
        }
    }
}

macro_rules! store_slot {
    (F, $p:expr, $v:expr) => { put_float($p, $v) };
    ($state:ident, $p:expr, $v:expr) => { *$p = to_slot!($state, $v) };
}
macro_rules! stores {
    ($in:ident, $n:ident, $n0:ident, $n1:ident, $n2:ident, $n3:ident) => {
        cached!($n, $in => V, |pc, sp, l, c, t, v| { store_slot!($in, l.add(u8_at(pc, 1) as usize), v); (2, sp) });
        cached!($n0, $in => V, |pc, sp, l, c, t, v| { store_slot!($in, l, v); (1, sp) });
        cached!($n1, $in => V, |pc, sp, l, c, t, v| { store_slot!($in, l.add(1), v); (1, sp) });
        cached!($n2, $in => V, |pc, sp, l, c, t, v| { store_slot!($in, l.add(2), v); (1, sp) });
        cached!($n3, $in => V, |pc, sp, l, c, t, v| { store_slot!($in, l.add(3), v); (1, sp) });
    };
}
stores!(T, t_xstore, t_xstore_0, t_xstore_1, t_xstore_2, t_xstore_3); // istore, astore
stores!(W, w_lstore, w_lstore_0, w_lstore_1, w_lstore_2, w_lstore_3);
stores!(F, f_fstore, f_fstore_0, f_fstore_1, f_fstore_2, f_fstore_3);
stores!(D, d_dstore, d_dstore_0, d_dstore_1, d_dstore_2, d_dstore_3);

// Binary cat-1 arithmetic: value2 = tos, value1 = memory top. T → T.
// Same arithmetic as the hot_ops helpers.
macro_rules! t_binop {
    ($name:ident, |$a:ident, $b:ident| $e:expr) => {
        tt!($name, |pc, sp, l, c, t, tos| {
            let $a: Slot = *sp.sub(1);
            let $b: Slot = Slot(tos);
            let r: Slot = $e;
            (1, sp.sub(1), r.0)
        });
    };
}
t_binop!(t_iadd, |a, b| Slot::int(a.as_int().wrapping_add(b.as_int())));
t_binop!(t_isub, |a, b| Slot::int(a.as_int().wrapping_sub(b.as_int())));
t_binop!(t_imul, |a, b| Slot::int(a.as_int().wrapping_mul(b.as_int())));
t_binop!(t_iand, |a, b| Slot::int(a.as_int() & b.as_int()));
t_binop!(t_ior, |a, b| Slot::int(a.as_int() | b.as_int()));
t_binop!(t_ixor, |a, b| Slot::int(a.as_int() ^ b.as_int()));
t_binop!(t_ishl, |a, b| Slot::int(((a.as_int() as u32) << (b.as_int() & 0x1F)) as i32));
t_binop!(t_ishr, |a, b| Slot::int(a.as_int() >> (b.as_int() & 0x1F)));
t_binop!(t_iushr, |a, b| Slot::int(((a.as_int() as u32) >> (b.as_int() & 0x1F)) as i32));
// The same for long, float and double: value1 = the memory top.
macro_rules! binop {
    ($name:ident, $s:ident, $slots:expr, |$a:ident, $b:ident| $e:expr) => {
        cached!($name, $s => $s, |pc, sp, l, c, t, v| {
            let $a = to_slot!($s, from_slot!($s, rd(sp, $slots)));
            let $b = to_slot!($s, v);
            (1, sp.sub($slots), $e)
        });
    };
}
binop!(w_ladd, W, 2, |a, b| Slot::long(a.as_long().wrapping_add(b.as_long())).0);
binop!(w_lsub, W, 2, |a, b| Slot::long(a.as_long().wrapping_sub(b.as_long())).0);
binop!(w_lmul, W, 2, |a, b| Slot::long(a.as_long().wrapping_mul(b.as_long())).0);
binop!(w_land, W, 2, |a, b| a.0 & b.0);
binop!(w_lor, W, 2, |a, b| a.0 | b.0);
binop!(w_lxor, W, 2, |a, b| a.0 ^ b.0);
binop!(f_fadd, F, 1, |a, b| a.as_float() + b.as_float());
binop!(f_fsub, F, 1, |a, b| a.as_float() - b.as_float());
binop!(f_fmul, F, 1, |a, b| a.as_float() * b.as_float());
binop!(f_fdiv, F, 1, |a, b| a.as_float() / b.as_float());
binop!(d_dadd, D, 2, |a, b| a.as_double() + b.as_double());
binop!(d_dsub, D, 2, |a, b| a.as_double() - b.as_double());
binop!(d_dmul, D, 2, |a, b| a.as_double() * b.as_double());
binop!(d_ddiv, D, 2, |a, b| a.as_double() / b.as_double());
// A zero divisor bails (the regular arm throws ArithmeticException).
cached!(w_ldiv, W => W, |pc, sp, l, c, t, tos| {
    let b = Slot(tos).as_long();
    if b == 0 { bail_in!(W, pc, sp, tos); }
    (1, sp.sub(2), Slot::long(rd(sp, 2).as_long().wrapping_div(b)).0)
});
cached!(w_lrem, W => W, |pc, sp, l, c, t, tos| {
    let b = Slot(tos).as_long();
    if b == 0 { bail_in!(W, pc, sp, tos); }
    (1, sp.sub(2), Slot::long(rd(sp, 2).as_long().wrapping_rem(b)).0)
});
cached!(w_lneg, W => W, |pc, sp, l, c, t, tos| { (1, sp, Slot::long(Slot(tos).as_long().wrapping_neg()).0) });
cached!(f_fneg, F => F, |pc, sp, l, c, t, v| { (1, sp, -v) });
cached!(d_dneg, D => D, |pc, sp, l, c, t, v| { (1, sp, -v) });
cached!(w_dup2, W => W, |pc, sp, l, c, t, tos| { *sp = Slot(tos); (1, sp.add(2), tos) });
cached!(f_dup, F => F, |pc, sp, l, c, t, v| { put_float(sp, v); (1, sp.add(1), v) });
cached!(d_dup2, D => D, |pc, sp, l, c, t, v| { *sp = Slot::double(v); (1, sp.add(2), v) });
cached!(w_pop2, W => V, |pc, sp, l, c, t, tos| { (1, sp) });
cached!(f_pop, F => V, |pc, sp, l, c, t, v| { (1, sp) });
cached!(d_pop2, D => V, |pc, sp, l, c, t, v| { (1, sp) });
// Comparisons. A NaN operand gives -1 (fcmpl, dcmpl) or 1 (fcmpg, dcmpg).
cached!(w_lcmp, W => T, |pc, sp, l, c, t, tos| {
    let (a, b) = (rd(sp, 2).as_long(), Slot(tos).as_long());
    (1, sp.sub(2), Slot::int((a > b) as i32 - (a < b) as i32).0)
});
cached!(f_fcmpl, F => T, |pc, sp, l, c, t, b| {
    let a = rd(sp, 1).as_float();
    (1, sp.sub(1), Slot::int((a > b) as i32 - !(a >= b) as i32).0)
});
cached!(f_fcmpg, F => T, |pc, sp, l, c, t, b| {
    let a = rd(sp, 1).as_float();
    (1, sp.sub(1), Slot::int(!(a <= b) as i32 - (a < b) as i32).0)
});
cached!(d_dcmpl, D => T, |pc, sp, l, c, t, b| {
    let a = rd(sp, 2).as_double();
    (1, sp.sub(2), Slot::int((a > b) as i32 - !(a >= b) as i32).0)
});
cached!(d_dcmpg, D => T, |pc, sp, l, c, t, b| {
    let a = rd(sp, 2).as_double();
    (1, sp.sub(2), Slot::int(!(a <= b) as i32 - (a < b) as i32).0)
});
// Unary: T → T.
tt!(t_ineg, |pc, sp, l, c, t, tos| { (1, sp, Slot::int(Slot(tos).as_int().wrapping_neg()).0) });
tt!(t_i2b, |pc, sp, l, c, t, tos| { (1, sp, Slot::int(Slot(tos).as_int() as i8 as i32).0) });
tt!(t_i2c, |pc, sp, l, c, t, tos| { (1, sp, Slot::int(Slot(tos).as_int() & 0xFFFF).0) });
tt!(t_i2s, |pc, sp, l, c, t, tos| { (1, sp, Slot::int(Slot(tos).as_int() as i16 as i32).0) });
tt!(t_iinc, |pc, sp, l, c, t, tos| {
    let p = l.add(u8_at(pc, 1) as usize);
    *p = Slot::int((*p).as_int().wrapping_add(u8_at(pc, 2) as i8 as i32));
    (3, sp, tos)
});
tt!(t_dup, |pc, sp, l, c, t, tos| { *sp = Slot(tos); (1, sp.add(1), tos) });
// [.., a], b in tos → [.., a, b, a], b.
tt!(t_dup2, |pc, sp, l, c, t, tos| {
    let a = rd(sp, 1);
    *sp = Slot(tos);
    *sp.add(1) = a;
    (1, sp.add(2), tos)
});
// [.., a], b → [.., b, a], b.
tt!(t_dup_x1, |pc, sp, l, c, t, tos| {
    *sp = rd(sp, 1);
    *sp.sub(1) = Slot(tos);
    (1, sp.add(1), tos)
});
// [.., a, b], c → [.., c, a, b], c.
tt!(t_dup_x2, |pc, sp, l, c, t, tos| {
    let (a, b) = (rd(sp, 2), rd(sp, 1));
    *sp = b;
    *sp.sub(1) = a;
    *sp.sub(2) = Slot(tos);
    (1, sp.add(1), tos)
});
tv!(t_pop, |pc, sp, l, c, t, tos| { (1, sp) });
tt!(t_checkcast, |pc, sp, l, c, t, tos| {
    if tos != 0 && quick_subtype(c, pc, tos) != Some(true) { bail_t!(pc, sp, tos); }
    (3, sp, tos)
});
vt!(v_instanceof, |pc, sp, l, c, t| {
    let r = rd(sp, 1).as_ref();
    let res = if r == 0 { 0 } else {
        match quick_subtype(c, pc, r) { Some(b) => b as i32, None => bail!(pc, sp) }
    };
    (3, sp.sub(1), Slot::int(res).0)
});
tt!(t_instanceof, |pc, sp, l, c, t, tos| {
    let res = if tos == 0 { 0 } else {
        match quick_subtype(c, pc, tos) { Some(b) => b as i32, None => bail_t!(pc, sp, tos) }
    };
    (3, sp, Slot::int(res).0)
});
tt!(t_arraylength, |pc, sp, l, c, t, tos| {
    if tos == 0 { bail_t!(pc, sp, tos); }
    let len = (*(tos as *const crate::runtime::types::Oop)).len;
    (1, sp, Slot::int(len as i32).0)
});

// Conversions (same arithmetic as the hot_ops helpers).
cached!(t_i2l, T => W, |pc, sp, l, c, t, tos| { (1, sp, Slot::long(Slot(tos).as_int() as i64).0) });
cached!(t_i2f, T => F, |pc, sp, l, c, t, tos| { (1, sp, Slot(tos).as_int() as f32) });
cached!(t_i2d, T => D, |pc, sp, l, c, t, tos| { (1, sp, Slot(tos).as_int() as f64) });
cached!(w_l2i, W => T, |pc, sp, l, c, t, tos| { (1, sp, Slot::int(Slot(tos).as_long() as i32).0) });
cached!(w_l2f, W => F, |pc, sp, l, c, t, tos| { (1, sp, Slot(tos).as_long() as f32) });
cached!(w_l2d, W => D, |pc, sp, l, c, t, tos| { (1, sp, Slot(tos).as_long() as f64) });
cached!(f_f2i, F => T, |pc, sp, l, c, t, v| { (1, sp, Slot::int(v as i32).0) });
cached!(f_f2l, F => W, |pc, sp, l, c, t, v| { (1, sp, Slot::long(v as i64).0) });
cached!(f_f2d, F => D, |pc, sp, l, c, t, v| { (1, sp, v as f64) });
cached!(d_d2i, D => T, |pc, sp, l, c, t, v| { (1, sp, Slot::int(v as i32).0) });
cached!(d_d2l, D => W, |pc, sp, l, c, t, v| { (1, sp, Slot::long(v as i64).0) });
cached!(d_d2f, D => F, |pc, sp, l, c, t, v| { (1, sp, v as f32) });

// Long shifts, the int count in tos: T → W.
macro_rules! t_lshift {
    ($name:ident, |$v:ident, $n:ident| $e:expr) => {
        cached!($name, T => W, |pc, sp, l, c, t, tos| {
            let $v: i64 = (*sp.sub(2)).as_long();
            let $n: u32 = (Slot(tos).as_int() & 0x3F) as u32;
            let r: i64 = $e;
            (1, sp.sub(2), Slot::long(r).0)
        });
    };
}
t_lshift!(t_lshl, |v, n| v << n);
t_lshift!(t_lshr, |v, n| v >> n);
t_lshift!(t_lushr, |v, n| ((v as u64) >> n) as i64);
// Cat-1 array loads: index = tos, array = memory top. T → T.
macro_rules! t_xaload {
    ($name:ident, |$v:ident: $t:ty| $conv:expr) => {
        tt!($name, |pc, sp, l, c, t, tos| {
            let Some(e) = elem::<$t>(*sp.sub(1), Slot(tos)) else { bail_t!(pc, sp, tos) };
            let $v: $t = *e;
            let r: Slot = $conv;
            (1, sp.sub(1), r.0)
        });
    };
}
t_xaload!(t_iaload, |v: i32| Slot::int(v));
t_xaload!(t_aaload, |v: NarrowOop| v.slot());
t_xaload!(t_baload, |v: i8| Slot::int(v as i32));
t_xaload!(t_caload, |v: u16| Slot::int(v as i32));
t_xaload!(t_saload, |v: i16| Slot::int(v as i32));
// laload, faload, daload.
cached!(t_laload, T => W, |pc, sp, l, c, t, tos| {
    let Some(e) = elem::<Slot>(*sp.sub(1), Slot(tos)) else { bail_t!(pc, sp, tos) };
    (1, sp.sub(1), (*e).0)
});
cached!(t_faload, T => F, |pc, sp, l, c, t, tos| {
    let Some(e) = elem::<f32>(*sp.sub(1), Slot(tos)) else { bail_t!(pc, sp, tos) };
    (1, sp.sub(1), *e)
});
cached!(t_daload, T => D, |pc, sp, l, c, t, tos| {
    let Some(e) = elem::<f64>(*sp.sub(1), Slot(tos)) else { bail_t!(pc, sp, tos) };
    (1, sp.sub(1), *e)
});
// lastore, fastore, dastore: [.., arr, idx] in memory.
macro_rules! wide_xastore {
    ($name:ident, $in:ident, $t:ty, |$v:ident| $conv:expr) => {
        cached!($name, $in => V, |pc, sp, l, c, t, $v| {
            let base = sp.sub(2);
            let Some(e) = elem::<$t>(*base, *base.add(1)) else { bail_in!($in, pc, sp, $v) };
            *e = $conv;
            (1, base)
        });
    };
}
wide_xastore!(w_lastore, W, Slot, |v| Slot(v));
wide_xastore!(f_fastore, F, f32, |v| v);
wide_xastore!(d_dastore, D, f64, |v| v);
// Cat-1 array stores (not aastore): value = tos, [.., arr, idx] in memory. T → V.
macro_rules! t_xastore {
    ($name:ident, $t:ty, |$arr:ident, $v:ident| $conv:expr) => {
        tv!($name, |pc, sp, l, c, t, tos| {
            let base = sp.sub(2);
            let $arr: Slot = *base;
            let Some(e) = elem::<$t>($arr, *base.add(1)) else { bail_t!(pc, sp, tos) };
            let $v: Slot = Slot(tos);
            *e = $conv;
            (1, base)
        });
    };
}
t_xastore!(t_iastore, i32, |_arr, v| v.as_int());
t_xastore!(t_bastore, i8, |arr, v| crate::runtime::types::bastore_value(arr.as_ref(), v.as_int()));
t_xastore!(t_castore, u16, |_arr, v| v.as_int() as u16);
t_xastore!(t_sastore, i16, |_arr, v| v.as_int() as i16);

// Branches consuming tos: T → V. Armed back-edge poll → bail (tos written back).
macro_rules! t_cond_branch {
    ($name:ident, $mem:expr, |$sp:ident, $tos:ident| $cond:expr) => {
        #[inline(never)]
        #[rustc_align(64)]
        #[allow(unused_variables)]
        unsafe fn $name<const COUNT: bool>(pc: *const u8, $sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, $tos: u64, _ft: Ft, _dt: Dt) -> Exit {
            let taken: bool = unsafe { $cond };
            if taken {
                let off = unsafe { i16_at(pc, 1) };
                if off < 0 && unsafe { poll_armed(c) } {
                    bail_t!(pc, $sp, $tos);
                }
                count_branch!(V, off, pc, unsafe { $sp.sub($mem) }, l, c, t, $tos, Ft::uninit(), Dt::uninit());
                next!(unsafe { pc.offset(off as isize) }, unsafe { $sp.sub($mem) }, l, c, t, $tos)
            } else {
                next!(unsafe { pc.add(3) }, unsafe { $sp.sub($mem) }, l, c, t, $tos)
            }
        }
    };
}
t_cond_branch!(t_ifeq, 0, |sp, tos| Slot(tos).as_int() == 0);
t_cond_branch!(t_ifne, 0, |sp, tos| Slot(tos).as_int() != 0);
t_cond_branch!(t_iflt, 0, |sp, tos| Slot(tos).as_int() < 0);
t_cond_branch!(t_ifge, 0, |sp, tos| Slot(tos).as_int() >= 0);
t_cond_branch!(t_ifgt, 0, |sp, tos| Slot(tos).as_int() > 0);
t_cond_branch!(t_ifle, 0, |sp, tos| Slot(tos).as_int() <= 0);
t_cond_branch!(t_ifnull, 0, |sp, tos| tos == 0);
t_cond_branch!(t_ifnonnull, 0, |sp, tos| tos != 0);
t_cond_branch!(t_if_icmpeq, 1, |sp, tos| rd(sp, 1).as_int() == Slot(tos).as_int());
t_cond_branch!(t_if_icmpne, 1, |sp, tos| rd(sp, 1).as_int() != Slot(tos).as_int());
t_cond_branch!(t_if_icmplt, 1, |sp, tos| rd(sp, 1).as_int() < Slot(tos).as_int());
t_cond_branch!(t_if_icmpge, 1, |sp, tos| rd(sp, 1).as_int() >= Slot(tos).as_int());
t_cond_branch!(t_if_icmpgt, 1, |sp, tos| rd(sp, 1).as_int() > Slot(tos).as_int());
t_cond_branch!(t_if_icmple, 1, |sp, tos| rd(sp, 1).as_int() <= Slot(tos).as_int());
t_cond_branch!(t_if_acmpne, 1, |sp, tos| rd(sp, 1).as_ref() != tos);
t_cond_branch!(t_if_acmpeq_fast, 1, |sp, tos| rd(sp, 1).as_ref() == tos);
#[inline(never)]
#[rustc_align(64)]
unsafe fn t_if_acmpeq<const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    if unsafe { guard_on() } { bail_t!(pc, sp, tos); }
    unsafe { become t_if_acmpeq_fast::<COUNT>(pc, sp, l, c, t, tos, Ft::uninit(), Dt::uninit()) }
}
#[inline(never)]
#[rustc_align(64)]
unsafe fn goto<const IN: usize, const COUNT: bool>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    let off = unsafe { i16_at(pc, 1) };
    if off < 0 && unsafe { poll_armed(c) } {
        return Exit::new(pc, unsafe { write_back::<IN>(sp, tos, ft, dt) });
    }
    count_branch!(IN, off, pc, sp, l, c, t, tos, ft, dt);
    next_in!(IN, unsafe { pc.offset(off as isize) }, sp, l, c, t, tos, ft, dt)
}

/// Leave a 3-byte field bytecode with `$val`, a field of tos state `$ty`, held.
macro_rules! leave_as {
    ($ty:expr, $pc:ident, $sp:expr, $val:expr, $l:ident, $c:ident, $t:ident, $tos:ident) => {{
        let (ty, nsp, val): (TosState, *mut Slot, Slot) = ($ty, $sp, $val);
        // The usual types first, as getfield_or_static does.
        if ty == TosState::Int || ty == TosState::Ref {
            leave!(T, $pc, (3, nsp, val.0), $l, $c, $t, $tos)
        } else if ty == TosState::Long {
            leave!(W, $pc, (3, nsp, val.0), $l, $c, $t, $tos)
        } else if ty == TosState::Float {
            leave!(F, $pc, (3, nsp, val.as_float()), $l, $c, $t, $tos)
        } else {
            leave!(D, $pc, (3, nsp, val.as_double()), $l, $c, $t, $tos)
        }
    }};
}

// Fields with the receiver in tos.
#[inline(never)]
#[rustc_align(64)]
unsafe fn t_getfield(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let cls = (*c).cls;
        if cls.is_null() { bail_t!(pc, sp, tos); }
        let Some(e) = (&*cls).resolved_fields.get(u16_at(pc, 1)).and_then(|c| c.get()) else { bail_t!(pc, sp, tos) };
        let obj_ref = tos;
        if obj_ref == 0 || guard_on() { bail_t!(pc, sp, tos); }
        patch_bytecode(pc, fast_getfield(e.field.ty()));
        let val = e.load(obj_ref);
        leave_as!(e.tos_state, pc, sp, val, l, c, t, tos)
    }
}
// putfield with a cat-1 value in tos (receiver in memory). T → V. A cat-2
// value spills and takes the V path.
#[inline(never)]
#[rustc_align(64)]
unsafe fn t_putfield(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, _ft: Ft, _dt: Dt) -> Exit {
    unsafe {
        let cls = (*c).cls;
        if cls.is_null() { bail_t!(pc, sp, tos); }
        let Some(e) = (&*cls).resolved_fields.get(u16_at(pc, 1)).and_then(|c| c.get()) else { bail_t!(pc, sp, tos) };
        if !(&*cls).constant_pool.is_member_linked(u16_at(pc, 1) as u16, PUTFIELD) { bail_t!(pc, sp, tos) }
        if e.field.is_wide() {
            *sp = Slot(tos);
            become op_putfield(pc, sp.add(1), l, c, t, tos, Ft::uninit(), Dt::uninit());
        }
        let obj_slot = sp.sub(1);
        let obj_ref = (*obj_slot).as_ref();
        if obj_ref == 0 || guard_on() { bail_t!(pc, sp, tos); }
        patch_bytecode(pc, fast_putfield(e.field.ty()));
        e.store(obj_ref, Slot(tos));
        next!(pc.add(3), obj_slot, l, c, t, tos)
    }
}

// The rewritten field bytecodes (TemplateTable::fast_accessfield, fast_storefield,
// fast_xaccess).
macro_rules! fast_getfield {
    ($vname:ident, $tname:ident, $out:ident, $ty:expr) => {
        cached!($vname, V => $out, |pc, sp, l, c, t, none| {
            let obj = rd(sp, 1).as_ref();
            if obj == 0 { bail!(pc, sp); }
            let Some(e) = fast_entry(c, pc, 1) else { bail!(pc, sp) };
            (3, sp.sub(1), from_slot!($out, e.load_as(obj, $ty)))
        });
        cached!($tname, T => $out, |pc, sp, l, c, t, tos| {
            if tos == 0 { bail_t!(pc, sp, tos); }
            let Some(e) = fast_entry(c, pc, 1) else { bail_t!(pc, sp, tos) };
            (3, sp, from_slot!($out, e.load_as(tos, $ty)))
        });
    };
}
fast_getfield!(v_fast_agetfield, t_fast_agetfield, T, ElemType::Ref);
fast_getfield!(v_fast_bgetfield, t_fast_bgetfield, T, ElemType::Byte);
fast_getfield!(v_fast_cgetfield, t_fast_cgetfield, T, ElemType::Char);
fast_getfield!(v_fast_sgetfield, t_fast_sgetfield, T, ElemType::Short);
fast_getfield!(v_fast_igetfield, t_fast_igetfield, T, ElemType::Int);
fast_getfield!(v_fast_lgetfield, t_fast_lgetfield, W, ElemType::Long);
fast_getfield!(v_fast_fgetfield, t_fast_fgetfield, F, ElemType::Float);
fast_getfield!(v_fast_dgetfield, t_fast_dgetfield, D, ElemType::Double);

macro_rules! fast_putfield {
    ($vname:ident, $cname:ident, $in:ident, $slots:expr, $ty:expr) => {
        handler!($vname, |pc, sp, l, c, t| {
            let obj = rd(sp, $slots + 1).as_ref();
            if obj == 0 { bail!(pc, sp); }
            let Some(e) = fast_entry(c, pc, 1) else { bail!(pc, sp) };
            e.store_as(obj, rd(sp, $slots), $ty);
            (3, sp.sub($slots + 1))
        });
        cached!($cname, $in => V, |pc, sp, l, c, t, v| {
            let obj = rd(sp, 1).as_ref();
            if obj == 0 { bail_in!($in, pc, sp, v); }
            let Some(e) = fast_entry(c, pc, 1) else { bail_in!($in, pc, sp, v) };
            e.store_as(obj, to_slot!($in, v), $ty);
            (3, sp.sub(1))
        });
    };
}
fast_putfield!(op_fast_aputfield, t_fast_aputfield, T, 1, ElemType::Ref);
fast_putfield!(op_fast_bputfield, t_fast_bputfield, T, 1, ElemType::Byte);
fast_putfield!(op_fast_zputfield, t_fast_zputfield, T, 1, ElemType::Boolean);
fast_putfield!(op_fast_cputfield, t_fast_cputfield, T, 1, ElemType::Char);
fast_putfield!(op_fast_iputfield, t_fast_iputfield, T, 1, ElemType::Int);
fast_putfield!(op_fast_lputfield, w_fast_lputfield, W, 2, ElemType::Long);
fast_putfield!(op_fast_fputfield, f_fast_fputfield, F, 1, ElemType::Float);
fast_putfield!(op_fast_dputfield, d_fast_dputfield, D, 2, ElemType::Double);

// aload_0 and the getfield after it. A null `this` (a static method's first
// argument) runs the two separately, so that the exception is the getfield's.
macro_rules! fast_access_0 {
    ($name:ident, $out:ident, $ty:expr) => {
        #[inline(never)]
        #[rustc_align(64)]
        unsafe fn $name<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
            unsafe {
                let nsp = write_back::<IN>(sp, tos, ft, dt);
                let obj = (*l).as_ref();
                if obj == 0 { return Exit::new(pc, nsp); }
                let Some(e) = fast_entry(c, pc, 2) else { return Exit::new(pc, nsp) };
                leave!($out, pc, (4, nsp, from_slot!($out, e.load_as(obj, $ty))), l, c, t, tos)
            }
        }
    };
}
fast_access_0!(fast_iaccess_0, T, ElemType::Int);
fast_access_0!(fast_aaccess_0, T, ElemType::Ref);
fast_access_0!(fast_faccess_0, F, ElemType::Float);

/// TemplateTable::aload_0_internal: pair an aload_0 with the fast getfield after
/// it. A getfield not rewritten yet delays the decision.
#[inline(always)]
unsafe fn rewrite_aload_0(pc: *const u8) {
    unsafe {
        match u8_at(pc, 1) {
            0xb4 => {}
            fast::IGETFIELD => patch_bytecode(pc, fast::IACCESS_0),
            fast::AGETFIELD => patch_bytecode(pc, fast::AACCESS_0),
            fast::FGETFIELD => patch_bytecode(pc, fast::FACCESS_0),
            _ => patch_bytecode(pc, fast::ALOAD_0),
        }
    }
}
producer!(aload_0, T, 1, |pc, l, c| { rewrite_aload_0(pc); (*l).0 });

/// getstatic: from any state to the one of the field's type.
#[inline(never)]
#[rustc_align(64)]
unsafe fn getstatic<const IN: usize>(pc: *const u8, sp: *mut Slot, l: *mut Slot, c: *mut Ctx, t: *const Handler, tos: u64, ft: Ft, dt: Dt) -> Exit {
    unsafe {
        let nsp = write_back::<IN>(sp, tos, ft, dt);
        let cls = (*c).cls;
        if cls.is_null() {
            return Exit::new(pc, nsp);
        }
        let Some(e) = (&*cls).resolved_statics.get(u16_at(pc, 1)).and_then(|c| c.get()) else { return Exit::new(pc, nsp) };
        let val = e.load();
        leave_as!(e.tos_state, pc, nsp, val, l, c, t, tos)
    }
}

// ─── Dispatch table ─────────────────────────────────────────────────────────
pub(crate) static TABLE: [Handler; 1280] = build_table::<false>();
/// With a compiler: calls and backward branches are counted, and methods with
/// compiled code run it.
#[cfg(jit)]
pub(crate) static COUNTING_TABLE: [Handler; 1280] = build_table::<true>();

/// The bytecodes entered in any state that leave in one of their own.
macro_rules! from_any_state {
    ($set:ident) => {
        $set! {
            0x01 => aconst_null,
            0x02 => iconst_m1, 0x03 => iconst_0, 0x04 => iconst_1, 0x05 => iconst_2,
            0x06 => iconst_3, 0x07 => iconst_4, 0x08 => iconst_5,
            0x09 => lconst_0, 0x0a => lconst_1,
            0x0b => fconst_0, 0x0c => fconst_1, 0x0d => fconst_2, 0x0e => dconst_0, 0x0f => dconst_1,
            0x10 => bipush, 0x11 => sipush, 0x12 => ldc, 0x14 => ldc2_w,
            0x15 => xload, 0x16 => lload, 0x17 => fload, 0x18 => dload, 0x19 => xload,
            0x1a => xload_0, 0x1b => xload_1, 0x1c => xload_2, 0x1d => xload_3,
            0x1e => lload_0, 0x1f => lload_1, 0x20 => lload_2, 0x21 => lload_3,
            0x22 => fload_0, 0x23 => fload_1, 0x24 => fload_2, 0x25 => fload_3,
            0x26 => dload_0, 0x27 => dload_1, 0x28 => dload_2, 0x29 => dload_3,
            0x2a => aload_0, 0x2b => xload_1, 0x2c => xload_2, 0x2d => xload_3,
            0xb2 => getstatic,
            0xd7 => fast_iaccess_0, 0xd8 => fast_aaccess_0, 0xd9 => xload_0, 0xde => fast_faccess_0,
        }
    };
}

/// V part, as a `const` so `spill::<IN, OP>` resolves its target at compile time.
struct VTable<const COUNT: bool>;
impl<const COUNT: bool> VTable<COUNT> { const HANDLERS: [Handler; 256] = build_v::<COUNT>(); }

const fn build_v<const COUNT: bool>() -> [Handler; 256] {
    let mut t = [Handler(bail); 256];
    macro_rules! set { ($($op:expr => $h:expr),* $(,)?) => { $( t[$op] = Handler($h); )* }; }
    set! {
        0x00 => op_nop,
        0x13 => op_ldc_w,
        0x2e => op_iaload, 0x2f => op_laload, 0x30 => op_faload, 0x31 => op_daload,
        0x32 => op_aaload, 0x33 => op_baload, 0x34 => op_caload, 0x35 => op_saload,
        0x36 => op_istore, 0x37 => op_lstore, 0x38 => op_fstore, 0x39 => op_dstore, 0x3a => op_astore,
        0x3b => op_istore_0, 0x3c => op_istore_1, 0x3d => op_istore_2, 0x3e => op_istore_3,
        0x3f => op_lstore_0, 0x40 => op_lstore_1, 0x41 => op_lstore_2, 0x42 => op_lstore_3,
        0x43 => op_fstore_0, 0x44 => op_fstore_1, 0x45 => op_fstore_2, 0x46 => op_fstore_3,
        0x47 => op_dstore_0, 0x48 => op_dstore_1, 0x49 => op_dstore_2, 0x4a => op_dstore_3,
        0x4b => op_astore_0, 0x4c => op_astore_1, 0x4d => op_astore_2, 0x4e => op_astore_3,
        0x4f => op_iastore, 0x50 => op_lastore, 0x51 => op_fastore, 0x52 => op_dastore,
        0x54 => op_bastore, 0x55 => op_castore, 0x56 => op_sastore,
        0x57 => op_pop, 0x58 => op_pop2, 0x59 => op_dup, 0x5a => op_dup_x1, 0x5b => op_dup_x2,
        0x5c => op_dup2, 0x5d => op_dup2_x1, 0x5e => op_dup2_x2, 0x5f => op_swap,
        0x60 => op_iadd, 0x61 => op_ladd, 0x62 => op_fadd, 0x63 => op_dadd,
        0x64 => op_isub, 0x65 => op_lsub, 0x66 => op_fsub, 0x67 => op_dsub,
        0x68 => op_imul, 0x69 => op_lmul, 0x6a => op_fmul, 0x6b => op_dmul,
        0x6c => op_idiv, 0x6d => op_ldiv, 0x6e => op_fdiv, 0x6f => op_ddiv,
        0x70 => op_irem, 0x71 => op_lrem, 0x72 => op_frem, 0x73 => op_drem,
        0x74 => op_ineg, 0x75 => op_lneg, 0x76 => op_fneg, 0x77 => op_dneg,
        0x78 => op_ishl, 0x79 => op_lshl, 0x7a => op_ishr, 0x7b => op_lshr, 0x7c => op_iushr, 0x7d => op_lushr,
        0x7e => op_iand, 0x7f => op_land, 0x80 => op_ior, 0x81 => op_lor, 0x82 => op_ixor, 0x83 => op_lxor,
        0x84 => op_iinc,
        0x85 => op_i2l, 0x86 => op_i2f, 0x87 => op_i2d, 0x88 => op_l2i, 0x89 => op_l2f, 0x8a => op_l2d,
        0x8b => op_f2i, 0x8c => op_f2l, 0x8d => op_f2d, 0x8e => op_d2i, 0x8f => op_d2l, 0x90 => op_d2f,
        0x91 => op_i2b, 0x92 => op_i2c, 0x93 => op_i2s,
        0x94 => op_lcmp, 0x95 => op_fcmpl, 0x96 => op_fcmpg, 0x97 => op_dcmpl, 0x98 => op_dcmpg,
        0x99 => op_ifeq::<COUNT>, 0x9a => op_ifne::<COUNT>, 0x9b => op_iflt::<COUNT>, 0x9c => op_ifge::<COUNT>, 0x9d => op_ifgt::<COUNT>, 0x9e => op_ifle::<COUNT>,
        0x9f => op_if_icmpeq::<COUNT>, 0xa0 => op_if_icmpne::<COUNT>, 0xa1 => op_if_icmplt::<COUNT>, 0xa2 => op_if_icmpge::<COUNT>,
        0xa3 => op_if_icmpgt::<COUNT>, 0xa4 => op_if_icmple::<COUNT>, 0xa5 => op_if_acmpeq::<COUNT>, 0xa6 => op_if_acmpne::<COUNT>,
        0xac => op_ireturn::<V>, 0xad => op_lreturn::<V>, 0xae => op_freturn::<V>, 0xaf => op_dreturn::<V>,
        0xb0 => op_areturn::<V>, 0xb1 => op_return::<V>, 0xdf => op_return_register_finalizer,
        0xb6 => op_invokevirtual::<COUNT>, 0xb7 => op_invokespecial::<COUNT>, 0xb8 => op_invokestatic::<COUNT>, 0xb9 => op_invokeinterface::<COUNT>,
        0xb2 => op_getstatic, 0xb3 => op_putstatic, 0xb4 => op_getfield, 0xb5 => op_putfield,
        0xbe => op_arraylength, 0xc0 => op_checkcast, 0xbb => op_new, 0x53 => op_aastore, 0xba => op_invokedynamic::<COUNT>, 0xaa => op_tableswitch::<COUNT>, 0xab => op_lookupswitch::<COUNT>,
        0xc6 => op_ifnull::<COUNT>, 0xc7 => op_ifnonnull::<COUNT>, 0xc8 => op_goto_w::<COUNT>,
    }
    set! { 0xbc => op_newarray, 0xbd => op_anewarray, }
    // V-state producers leave the value in its register.
    macro_rules! set_v { ($($op:literal => $h:ident),* $(,)?) => { $( t[$op] = Handler($h::<V>); )* }; }
    from_any_state!(set_v);
    set! { 0xa7 => goto::<V, COUNT> }
    set! {
        0xcb => v_fast_agetfield, 0xcc => v_fast_bgetfield, 0xcd => v_fast_cgetfield,
        0xce => v_fast_igetfield, 0xcf => v_fast_lgetfield, 0xd0 => v_fast_sgetfield,
        0xda => v_fast_fgetfield, 0xdb => v_fast_dgetfield,
        0xd1 => op_fast_aputfield, 0xd2 => op_fast_bputfield, 0xd3 => op_fast_zputfield,
        0xd4 => op_fast_cputfield, 0xd5 => op_fast_iputfield, 0xd6 => op_fast_lputfield,
        0xdc => op_fast_fputfield, 0xdd => op_fast_dputfield,
        0xc1 => v_instanceof,
    }
    t
}

const fn build_table<const COUNT: bool>() -> [Handler; 1280] {
    let mut t = [Handler(bail); 1280];
    let mut i = 0;
    while i < T { t[i] = VTable::<COUNT>::HANDLERS[i]; i += 1; }
    // Other states: every opcode's default entry writes the value back and falls
    // into its V handler with a direct jump (HotSpot generates such an entry per
    // template); the variants override below.
    macro_rules! spills { ($($op:literal)*) => { $(
        t[T + $op] = Handler(spill::<T, $op, COUNT>);
        t[W + $op] = Handler(spill::<W, $op, COUNT>);
        t[F + $op] = Handler(spill::<F, $op, COUNT>);
        t[D + $op] = Handler(spill::<D, $op, COUNT>);
    )* }; }
    spills! {
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23
            24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47
            48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71
            72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95
            96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119
            120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139 140 141 142 143
            144 145 146 147 148 149 150 151 152 153 154 155 156 157 158 159 160 161 162 163 164 165 166 167
            168 169 170 171 172 173 174 175 176 177 178 179 180 181 182 183 184 185 186 187 188 189 190 191
            192 193 194 195 196 197 198 199 200 201 202 203 204 205 206 207 208 209 210 211 212 213 214 215
            216 217 218 219 220 221 222 223 224 225 226 227 228 229 230 231 232 233 234 235 236 237 238 239
            240 241 242 243 244 245 246 247 248 249 250 251 252 253 254 255
    }
    macro_rules! set_cached { ($($op:literal => $h:ident),* $(,)?) => { $(
        t[T + $op] = Handler($h::<T>);
        t[W + $op] = Handler($h::<W>);
        t[F + $op] = Handler($h::<F>);
        t[D + $op] = Handler($h::<D>);
    )* }; }
    from_any_state!(set_cached);
    t[T + 0xa7] = Handler(goto::<T, COUNT>);
    t[W + 0xa7] = Handler(goto::<W, COUNT>);
    t[F + 0xa7] = Handler(goto::<F, COUNT>);
    t[D + 0xa7] = Handler(goto::<D, COUNT>);
    macro_rules! set { ($s:ident: $($op:expr => $h:expr),* $(,)?) => { $( t[$s + $op] = Handler($h); )* }; }
    set! { T:
        0xcb => t_fast_agetfield, 0xcc => t_fast_bgetfield, 0xcd => t_fast_cgetfield,
        0xce => t_fast_igetfield, 0xcf => t_fast_lgetfield, 0xd0 => t_fast_sgetfield,
        0xda => t_fast_fgetfield, 0xdb => t_fast_dgetfield,
        0xd1 => t_fast_aputfield, 0xd2 => t_fast_bputfield, 0xd3 => t_fast_zputfield,
        0xd4 => t_fast_cputfield, 0xd5 => t_fast_iputfield,
        0x2e => t_iaload, 0x2f => t_laload, 0x30 => t_faload, 0x31 => t_daload,
        0x32 => t_aaload, 0x33 => t_baload, 0x34 => t_caload, 0x35 => t_saload,
        0x36 => t_xstore, 0x3a => t_xstore,
        0x3b => t_xstore_0, 0x3c => t_xstore_1, 0x3d => t_xstore_2, 0x3e => t_xstore_3,
        0x4b => t_xstore_0, 0x4c => t_xstore_1, 0x4d => t_xstore_2, 0x4e => t_xstore_3,
        0x4f => t_iastore, 0x54 => t_bastore, 0x55 => t_castore, 0x56 => t_sastore,
        0x57 => t_pop, 0x59 => t_dup, 0x5a => t_dup_x1, 0x5b => t_dup_x2, 0x5c => t_dup2,
        0x60 => t_iadd, 0x64 => t_isub, 0x68 => t_imul,
        0x74 => t_ineg, 0x78 => t_ishl, 0x7a => t_ishr, 0x7c => t_iushr,
        0x7e => t_iand, 0x80 => t_ior, 0x82 => t_ixor,
        0x79 => t_lshl, 0x7b => t_lshr, 0x7d => t_lushr,
        0x85 => t_i2l, 0x86 => t_i2f, 0x87 => t_i2d,
        0x84 => t_iinc, 0x91 => t_i2b, 0x92 => t_i2c, 0x93 => t_i2s,
        0x99 => t_ifeq::<COUNT>, 0x9a => t_ifne::<COUNT>, 0x9b => t_iflt::<COUNT>, 0x9c => t_ifge::<COUNT>, 0x9d => t_ifgt::<COUNT>, 0x9e => t_ifle::<COUNT>,
        0x9f => t_if_icmpeq::<COUNT>, 0xa0 => t_if_icmpne::<COUNT>, 0xa1 => t_if_icmplt::<COUNT>, 0xa2 => t_if_icmpge::<COUNT>,
        0xa3 => t_if_icmpgt::<COUNT>, 0xa4 => t_if_icmple::<COUNT>, 0xa5 => t_if_acmpeq::<COUNT>, 0xa6 => t_if_acmpne::<COUNT>,
        0xac => op_ireturn::<T>, 0xb0 => op_areturn::<T>,
        0xb4 => t_getfield, 0xb5 => t_putfield,
        0xbe => t_arraylength, 0xc0 => t_checkcast, 0xc1 => t_instanceof, 0xc6 => t_ifnull::<COUNT>, 0xc7 => t_ifnonnull::<COUNT>,
    }
    set! { W:
        0x37 => w_lstore, 0x3f => w_lstore_0, 0x40 => w_lstore_1, 0x41 => w_lstore_2, 0x42 => w_lstore_3,
        0x50 => w_lastore, 0x58 => w_pop2, 0x5c => w_dup2,
        0x61 => w_ladd, 0x65 => w_lsub, 0x69 => w_lmul, 0x6d => w_ldiv, 0x71 => w_lrem, 0x75 => w_lneg,
        0x7f => w_land, 0x81 => w_lor, 0x83 => w_lxor,
        0x88 => w_l2i, 0x89 => w_l2f, 0x8a => w_l2d, 0x94 => w_lcmp,
        0xad => op_lreturn::<W>, 0xd6 => w_fast_lputfield,
    }
    set! { F:
        0x38 => f_fstore, 0x43 => f_fstore_0, 0x44 => f_fstore_1, 0x45 => f_fstore_2, 0x46 => f_fstore_3,
        0x51 => f_fastore, 0x57 => f_pop, 0x59 => f_dup,
        0x62 => f_fadd, 0x66 => f_fsub, 0x6a => f_fmul, 0x6e => f_fdiv, 0x76 => f_fneg,
        0x8b => f_f2i, 0x8c => f_f2l, 0x8d => f_f2d, 0x95 => f_fcmpl, 0x96 => f_fcmpg,
        0xae => op_freturn::<F>, 0xdc => f_fast_fputfield,
    }
    set! { D:
        0x39 => d_dstore, 0x47 => d_dstore_0, 0x48 => d_dstore_1, 0x49 => d_dstore_2, 0x4a => d_dstore_3,
        0x52 => d_dastore, 0x58 => d_pop2, 0x5c => d_dup2,
        0x63 => d_dadd, 0x67 => d_dsub, 0x6b => d_dmul, 0x6f => d_ddiv, 0x77 => d_dneg,
        0x8e => d_d2i, 0x8f => d_d2l, 0x90 => d_d2f, 0x97 => d_dcmpl, 0x98 => d_dcmpg,
        0xaf => op_dreturn::<D>, 0xdd => d_fast_dputfield,
    }
    t
}
