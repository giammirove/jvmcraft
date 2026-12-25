#![allow(dead_code)]

use crate::runtime::compressed_oops::NarrowOop;
use super::*;
use crate::runtime::{frame, types};
use color_eyre::eyre::eyre;

/// Branch/goto ops as separate functions (for profiler visibility).
impl JavaThread {
    #[inline(always)]
    pub(crate) fn op_if_icmp(&mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8, pc: usize, op: u8) {
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        frame.stack_top -= 2;
        let hi = unsafe { *code.add(pc + 1) } as u16;
        let lo = unsafe { *code.add(pc + 2) } as u16;
        let offset = ((hi << 8) | lo) as i16;
        frame.pc = pc + 3;
        let branch = match op {
            0x9f => a == b, 0xa0 => a != b,
            0xa1 => a < b, 0xa2 => a >= b,
            0xa3 => a > b, _ => a <= b,
        };
        if branch {
            frame.pc = (pc as i32 + offset as i32) as usize;
        }
    }

    #[inline(always)]
    pub(crate) fn op_if_cond(&mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8, pc: usize, op: u8) {
        frame.stack_top -= 1;
        let v = unsafe { (*arena_ptr.add(frame.stack_top)).as_int() };
        let hi = unsafe { *code.add(pc + 1) } as u16;
        let lo = unsafe { *code.add(pc + 2) } as u16;
        let offset = ((hi << 8) | lo) as i16;
        frame.pc = pc + 3;
        let branch = match op {
            0x99 => v == 0, 0x9a => v != 0,
            0x9b => v < 0, 0x9c => v >= 0,
            0x9d => v > 0, _ => v <= 0,
        };
        if branch {
            frame.pc = (pc as i32 + offset as i32) as usize;
        }
    }

    #[inline(always)]
    pub(crate) fn op_goto(&mut self, frame: &mut frame::Frame, code: *const u8, pc: usize) {
        let hi = unsafe { *code.add(pc + 1) } as u16;
        let lo = unsafe { *code.add(pc + 2) } as u16;
        let offset = ((hi << 8) | lo) as i16;
        frame.pc = (pc as i32 + offset as i32) as usize;
    }
}

/// Hot-path methods for ops that need heap access but should stay in the inner loop.
/// These take frame + arena_ptr directly instead of re-fetching.
impl JavaThread {
    #[inline(always)]
    pub(crate) fn hot_iaload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Read elements ptr + len from the flat Oop header — no Instance deref,
        // no enum match. data_ptr is null only for a
        // non-array slot, which the verifier precludes; keep the guard → NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = types::Slot::int(unsafe { *(elems_ptr as *const i32).add(idx) });
        unsafe { *arena_ptr.add(frame.stack_top) = val; }
        frame.stack_top += 1;
    }

    #[inline(always)]
    pub(crate) fn hot_aaload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const NarrowOop).add(idx) }.slot();
        unsafe { *arena_ptr.add(frame.stack_top) = val; }
        frame.stack_top += 1;
    }

    #[inline(always)]
    pub(crate) fn hot_baload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const i8).add(idx) } as i32;
        unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::int(val); }
        frame.stack_top += 1;
    }

    #[inline(always)]
    pub(crate) fn hot_caload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const u16).add(idx) } as i32;
        unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::int(val); }
        frame.stack_top += 1;
    }

    #[inline(always)]
    pub(crate) fn hot_iastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { *arena_ptr.add(frame.stack_top - 1) };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut i32).add(idx) = value.as_int(); }
    }

    #[inline(always)]
    pub(crate) fn hot_arraylength(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_ref() };
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (eptr, len) = vm!(self, heap).array_header(arr_ref);
        if eptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        unsafe { *arena_ptr.add(frame.stack_top - 1) = types::Slot::int(len as i32); }
    }

    /// BASTORE — byte/boolean array store (same pattern as hot_iastore).
    #[inline(always)]
    pub(crate) fn hot_bastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut i8).add(idx) = types::bastore_value(arr_ref, value); }
    }

    /// FDIV — float division (throws ArithmeticException on /0).
    #[inline(always)]
    pub(crate) fn hot_fdiv(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) {
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_float() };
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_float() };
        frame.stack_top -= 1;
        unsafe { *arena_ptr.add(frame.stack_top - 1) = types::Slot::float(a / b); }
    }

    /// DDIV — double division (IEEE 754: /0 → Infinity/NaN, never throws).
    #[inline(always)]
    pub(crate) fn hot_ddiv(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) {
        frame.stack_top -= 1;
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_double() };
        frame.stack_top -= 1;
        frame.stack_top -= 1;
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_double() };
        let r = types::Slot::double(a / b);
        unsafe { *arena_ptr.add(frame.stack_top - 1) = r; }
        unsafe { *arena_ptr.add(frame.stack_top) = r; }
        frame.stack_top += 1;
    }

    /// LREM — long remainder. Returns false on /0 (caller throws ArithmeticException).
    #[inline(always)]
    pub(crate) fn hot_lrem(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) -> bool {
        frame.stack_top -= 1;
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_long() };
        frame.stack_top -= 1;
        frame.stack_top -= 1;
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_long() };
        if b == 0 { return false; }
        let result = a.wrapping_sub(a.wrapping_div(b).wrapping_mul(b));
        let r = types::Slot::long(result);
        unsafe { *arena_ptr.add(frame.stack_top - 1) = r; }
        unsafe { *arena_ptr.add(frame.stack_top) = r; }
        frame.stack_top += 1;
        true
    }

    /// LDIV — long division. Returns false on /0 (caller throws ArithmeticException).
    #[inline(always)]
    pub(crate) fn hot_ldiv(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) -> bool {
        frame.stack_top -= 1;
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_long() };
        frame.stack_top -= 1;
        frame.stack_top -= 1;
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_long() };
        if b == 0 { return false; }
        let r = types::Slot::long(a.wrapping_div(b));
        unsafe { *arena_ptr.add(frame.stack_top - 1) = r; }
        unsafe { *arena_ptr.add(frame.stack_top) = r; }
        frame.stack_top += 1;
        true
    }

    /// IREM — integer remainder. Returns false on /0 (caller throws ArithmeticException).
    #[inline(always)]
    pub(crate) fn hot_irem(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) -> bool {
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        if b == 0 { return false; }
        frame.stack_top -= 1;
        let result = a.wrapping_sub(a.wrapping_div(b).wrapping_mul(b));
        unsafe { *arena_ptr.add(frame.stack_top - 1) = types::Slot::int(result); }
        true
    }

    /// IDIV — integer division. Returns false on /0 (caller throws ArithmeticException).
    #[inline(always)]
    pub(crate) fn hot_idiv(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot,
    ) -> bool {
        let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        if b == 0 { return false; }
        frame.stack_top -= 1;
        unsafe { *arena_ptr.add(frame.stack_top - 1) = types::Slot::int(a.wrapping_div(b)); }
        true
    }

    /// DASTORE — double array store (cat2: same layout as lastore).
    #[inline(always)]
    pub(crate) fn hot_dastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        frame.stack_top -= 1;
        let value = unsafe { *arena_ptr.add(frame.stack_top - 1) };
        frame.stack_top -= 1;
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut types::Slot).add(idx) = value; }
    }

    /// LASTORE — long array store (cat2: pops 2 value slots + index + arrayref).
    #[inline(always)]
    pub(crate) fn hot_lastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        frame.stack_top -= 1;
        let value = unsafe { *arena_ptr.add(frame.stack_top - 1) };
        frame.stack_top -= 1;
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut types::Slot).add(idx) = value; }
    }

    /// DALOAD — double array load (cat2: pushes 2 slots, same as laload).
    #[inline(always)]
    pub(crate) fn hot_daload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const types::Slot).add(idx) };
        unsafe { *arena_ptr.add(frame.stack_top) = val; }
        frame.stack_top += 2;
    }

    /// LALOAD — long array load (cat2: pushes 2 slots).
    #[inline(always)]
    pub(crate) fn hot_laload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const types::Slot).add(idx) };
        unsafe { *arena_ptr.add(frame.stack_top) = val; }
        frame.stack_top += 2;
    }

    /// FASTORE — float array store.
    #[inline(always)]
    pub(crate) fn hot_fastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { *arena_ptr.add(frame.stack_top - 1) };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut i32).add(idx) = value.as_int(); }
    }

    /// FALOAD — float array load (same element size as iaload).
    #[inline(always)]
    pub(crate) fn hot_faload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = types::Slot::int(unsafe { *(elems_ptr as *const i32).add(idx) });
        unsafe { *arena_ptr.add(frame.stack_top) = val; }
        frame.stack_top += 1;
    }

    /// SALOAD — short array load.
    #[inline(always)]
    pub(crate) fn hot_saload(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
        frame.stack_top -= 2;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        let val = unsafe { *(elems_ptr as *const i16).add(idx) } as i32;
        unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::int(val); }
        frame.stack_top += 1;
    }

    /// AASTORE — object array store (with type check).
    #[inline(always)]
    pub(crate) fn hot_aastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { *arena_ptr.add(frame.stack_top - 1) };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // JVMS §aastore runtime-check order: NullPointerException (null array,
        // handled above) → ArrayIndexOutOfBoundsException (bad index) → then the
        // element-type assignability check. Do the bounds check FIRST.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        // Element-type check: storing a value not assignable to the array's
        // component type throws ArrayStoreException (JVMS §aastore) — NOT
        // ClassCastException. `null` is assignable to any reference component.
        if !value.is_null() {
            let obj_ref = value.as_ref();
            let type_ok = match self.aastore_type_ok(arr_ref, obj_ref) {
                Ok(v) => v,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return; }
            };
            if !type_ok {
                let obj_class_name = vm!(self, heap).classname_of(obj_ref).to_owned();
                // HotSpot's ArrayStoreException message is the offending value's
                // class name (see ClassCastException-vs-ASE in the JLS).
                self.pending_exception = Some(self.alloc_exception_msg(
                    "java/lang/ArrayStoreException", &obj_class_name.replace('/', ".")).0);
                return;
            }
        }
        unsafe {
            let p = (elems_ptr as *mut NarrowOop).add(idx);
            *p = NarrowOop::encode(value.as_ref());
            crate::runtime::cardtable::mark(p);
        }
    }

    /// SASTORE — short array store.
    #[inline(always)]
    pub(crate) fn hot_sastore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut i16).add(idx) = value as i16; }
    }

    /// CASTORE — char array store.
    #[inline(always)]
    pub(crate) fn hot_castore(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, _pc: usize, _min_frames: usize,
    ) {
        let value = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
        let index = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
        let arr_ref = unsafe { (*arena_ptr.add(frame.stack_top - 3)).as_ref() };
        frame.stack_top -= 3;
        if arr_ref == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return;
        }
        // Store path reads the flat Oop header —
        // no Instance deref, no enum match. Null data_ptr ⇒ non-array ⇒ NPE.
        let (elems_ptr, len) = vm!(self, heap).array_header(arr_ref);
        if elems_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return;
        }
        let idx = index as usize;
        if idx >= len {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/ArrayIndexOutOfBoundsException", &format!("Index {} out of bounds for length {}", index, len)).0);
            return;
        }
        unsafe { *(elems_ptr as *mut u16).add(idx) = value as u16; }
    }

    // (hot_instanceof / hot_checkcast removed: the instanceof null-result +
    // resolved-klass subtype fast path and the checkcast null-skip are now
    // inlined directly in the dispatch loop's hot match arms — see
    // src/runtime/jvm/mod.rs 0xc1 / 0xc0. The full type check / CCE still lives
    // in exec_instanceof / exec_checkcast, reached via cold_instanceof /
    // cold_checkcast on the miss.)

    /// LOOKUPSWITCH — zero-alloc implementation scanning match-offset pairs from bytecode.
    #[inline(always)]
    pub(crate) fn hot_lookupswitch(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8, pc: usize,
    ) {
        let curr_pc = frame.pc;
        let padding = (4 - (curr_pc % 4)) % 4;
        let mut pos = curr_pc + padding;

        let read_i32 = |p: usize| -> i32 {
            let b0 = unsafe { *code.add(p) } as i32;
            let b1 = unsafe { *code.add(p + 1) } as i32;
            let b2 = unsafe { *code.add(p + 2) } as i32;
            let b3 = unsafe { *code.add(p + 3) } as i32;
            (b0 << 24) | (b1 << 16) | (b2 << 8) | b3
        };

        let default = read_i32(pos); pos += 4;
        let npairs = read_i32(pos) as usize; pos += 4;

        frame.stack_top -= 1;
        let key = unsafe { (*arena_ptr.add(frame.stack_top)).as_int() };

        let mut offset = default;
        for i in 0..npairs {
            let match_val = read_i32(pos + i * 8);
            if key == match_val {
                offset = read_i32(pos + i * 8 + 4);
                break;
            }
        }

        frame.pc = (pc as i32 + offset) as usize;
    }

    /// TABLESWITCH — zero-alloc implementation reading jump offsets directly from bytecode.
    #[inline(always)]
    pub(crate) fn hot_tableswitch(
        frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8, pc: usize,
    ) {
        let curr_pc = frame.pc; // pc already advanced past opcode
        let padding = (4 - (curr_pc % 4)) % 4;
        let mut pos = curr_pc + padding;

        let read_i32 = |p: usize| -> i32 {
            let b0 = unsafe { *code.add(p) } as i32;
            let b1 = unsafe { *code.add(p + 1) } as i32;
            let b2 = unsafe { *code.add(p + 2) } as i32;
            let b3 = unsafe { *code.add(p + 3) } as i32;
            (b0 << 24) | (b1 << 16) | (b2 << 8) | b3
        };

        let default = read_i32(pos); pos += 4;
        let low = read_i32(pos); pos += 4;
        let high = read_i32(pos); pos += 4;

        frame.stack_top -= 1;
        let index = unsafe { (*arena_ptr.add(frame.stack_top)).as_int() };

        let offset = if index < low || index > high {
            default
        } else {
            let entry = (index - low) as usize;
            read_i32(pos + entry * 4)
        };

        frame.pc = (pc as i32 + offset) as usize;
    }

    /// LDC2W — loads Long/Double constant via flat arrays (like HotSpot's long_at/double_at).
    #[inline(always)]
    pub(crate) fn hot_ldc2w(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8,
    ) {
        let hi = unsafe { *code.add(frame.pc) } as u16;
        let lo = unsafe { *code.add(frame.pc + 1) } as u16;
        let index = ((hi << 8) | lo) as usize;
        frame.pc += 2;
        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() {
            self.pending_exception = Some(self.alloc_exception_msg("java/lang/InternalError", "ldc2w: null class_ptr").0);
            return;
        }
        let class = unsafe { &*class_ptr };
        let tag = class.constant_pool.tags[index];
        let bits = class.constant_pool.values[index];
        let slot = match tag {
            5 => types::Slot::long(bits as i64),
            6 => types::Slot::double(f64::from_bits(bits)),
            _ => {
                self.pending_exception = Some(self.alloc_exception_msg("java/lang/InternalError", &format!("ldc2w: unexpected CP tag {}", tag)).0);
                return;
            }
        };
        unsafe { *arena_ptr.add(frame.stack_top) = slot; }
        frame.stack_top += 2;
    }

    /// INVOKEVIRTUAL fast path: per-callsite IC cache hit → dispatch via vtable.
    /// Returns true if handled (frame pushed or intrinsic ran).
    #[inline(always)]
    pub(crate) fn hot_invokevirtual(
        &mut self, frame: &mut frame::Frame, code: *const u8,
    ) -> bool {
        let hi = unsafe { *code.add(frame.pc) } as u16;
        let lo = unsafe { *code.add(frame.pc + 1) } as u16;
        let index = (hi << 8) | lo;
        frame.pc += 2;

        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() { return false; }
        match self.virtual_ic_dispatch(class_ptr, index) {
            Ok(Some(())) => true,
            Ok(None) => false,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                false
            }
        }
    }

    /// INVOKEINTERFACE resident fast path — mirror of hot_invokevirtual but for
    /// the 4-byte interface operand (index:2, count:1, zero:1). Without this,
    /// every invokeinterface left the resident dispatch loop (break 'dispatch)
    /// and re-entered per call — the dominant cost in Minecraft worldgen, which
    /// evaluates the DensityFunction tree almost entirely via `invokeinterface
    /// DensityFunction.compute`. Uses the same per-callsite IC as virtual.
    /// On the slow-path return the caller must rewind pc by 4 and run
    /// exec_invokeinterface (which re-reads all four operand bytes).
    #[inline(always)]
    pub(crate) fn hot_invokeinterface(
        &mut self, frame: &mut frame::Frame, code: *const u8,
    ) -> bool {
        let hi = unsafe { *code.add(frame.pc) } as u16;
        let lo = unsafe { *code.add(frame.pc + 1) } as u16;
        let index = (hi << 8) | lo;
        // Skip count (byte 3) and the mandatory zero (byte 4).
        frame.pc += 4;

        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() { return false; }
        match self.virtual_ic_dispatch(class_ptr, index) {
            Ok(Some(())) => true,
            Ok(None) => false,
            Err(e) => {
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
                false
            }
        }
    }

    /// INVOKESTATIC fast path: per-callsite cache hit with cached_code → push frame directly.
    /// Returns true if handled (frame pushed, caller should continue 'reload).
    #[inline(always)]
    pub(crate) fn hot_invokestatic(
        &mut self, frame: &mut frame::Frame, code: *const u8,
    ) -> bool {
        let hi = unsafe { *code.add(frame.pc) } as u16;
        let lo = unsafe { *code.add(frame.pc + 1) } as u16;
        let index = (hi << 8) | lo;
        frame.pc += 2;

        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() { return false; }
        let caller_cf = unsafe { &*class_ptr };
        let entry = match caller_cf.resolved_methods.get(index as usize).and_then(|ao| ao.get()) {
            Some(e) => e,
            _ => return false,
        };
        if entry.intrinsic_id != 0 {
            match self.call_static_intrinsic(entry.intrinsic_id) {
                Ok(Some(_)) => return true,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return false; }
                _ => {}
            }
        }
        if entry.mh_link != crate::class_loader::class_file::MH_LINK_NONE {
            return match self.link_to_intrinsic(entry.mh_link, entry.arg_slots as usize) {
                Ok(()) => true,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); false }
            };
        }
        // A native is called through its linked entry like any other
        // resolved static target (HotSpot: the method's native entry).
        if entry.is_native {
            return match self.call_native_linked(&entry.native_link, true, &entry.declaring_class, &entry.method_name, &entry.method_desc) {
                Ok(_) => true,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); false }
            };
        }
        if let Some(cached) = entry.cached_code {
            match self.pop_args_and_push_frame_cached_static(cached, entry.arg_slots as usize) {
                Ok(_) => return true,
                Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return false; }
            }
        }
        false
    }

    /// LDCW fast path: direct flat-array access for Integer/Float/String (wide index).
    #[inline(always)]
    pub(crate) fn hot_ldcw(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8,
    ) -> bool {
        let hi = unsafe { *code.add(frame.pc) } as u16;
        let lo = unsafe { *code.add(frame.pc + 1) } as u16;
        let index = ((hi << 8) | lo) as usize;
        frame.pc += 2;
        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() { return false; }
        let class = unsafe { &*class_ptr };
        let tag = class.constant_pool.tags[index];
        match tag {
            3 => {
                let val = class.constant_pool.values[index] as i32;
                unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::int(val); }
                frame.stack_top += 1;
                true
            }
            4 => {
                let bits = class.constant_pool.values[index] as u32;
                unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::float(f32::from_bits(bits)); }
                frame.stack_top += 1;
                true
            }
            8 => {
                if let Some(&obj_ref) = class.resolved_references.get(index).and_then(|c| c.get()) {
                    unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::obj_ref(obj_ref); }
                    frame.stack_top += 1;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// LDC fast path: direct flat-array access for Integer/Float/String (like HotSpot).
    #[inline(always)]
    pub(crate) fn hot_ldc(
        &mut self, frame: &mut frame::Frame, arena_ptr: *mut types::Slot, code: *const u8,
    ) -> bool {
        let index = unsafe { *code.add(frame.pc) } as usize;
        frame.pc += 1;
        let class_ptr = frame.class_ptr;
        if class_ptr.is_null() { return false; }
        let class = unsafe { &*class_ptr };
        let tag = class.constant_pool.tags[index];
        match tag {
            3 => { // Integer
                let val = class.constant_pool.values[index] as i32;
                unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::int(val); }
                frame.stack_top += 1;
                true
            }
            4 => { // Float
                let bits = class.constant_pool.values[index] as u32;
                unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::float(f32::from_bits(bits)); }
                frame.stack_top += 1;
                true
            }
            8 => { // String — check resolved_references cache
                if let Some(&obj_ref) = class.resolved_references.get(index).and_then(|c| c.get()) {
                    unsafe { *arena_ptr.add(frame.stack_top) = types::Slot::obj_ref(obj_ref); }
                    frame.stack_top += 1;
                    true
                } else {
                    false // fall to cold path which will resolve + cache
                }
            }
            _ => false,
        }
    }

    // (hot_getstatic / hot_putstatic removed: the IC-hit fast path is now inlined
    // directly in the dispatch loop's hot match arms — see src/runtime/jvm/mod.rs
    // 0xb2 / 0xb3 — operating on lpc/sp and spilling to cold_getstatic /
    // cold_putstatic only on the cache miss.)

    /// WIDE cold fallback.
    #[inline(never)]
    pub(crate) fn cold_wide(&mut self, _pc: usize, _min_frames: usize) {
        let wide_op = match self.frames.last_mut().unwrap().read_ju1() {
            Ok(v) => v,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return; }
        };
        let index = match self.frames.last_mut().unwrap().read_ju2() {
            Ok(v) => v as usize,
            Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return; }
        };
        let frame = self.frames.last_mut().unwrap();
        let arena_ptr = self.arena.as_mut_ptr();
        // Cold path: thread sp through frame.stack_top locally (ops now take/
        // return the register-resident sp — SP-PIN). Compute into a temp, then
        // write back, to avoid borrowing `frame` for the assignment target while
        // the op holds an immutable borrow of it.
        let sp0 = frame.stack_top;
        match wide_op {
            21 | 23 | 25 => { let nsp = hot_ops::op_iload(frame, arena_ptr, hot_ops::Sp::at(arena_ptr, sp0), index); frame.stack_top = nsp.index(arena_ptr); }
            22 | 24 => { let nsp = hot_ops::op_lload(frame, arena_ptr, hot_ops::Sp::at(arena_ptr, sp0), index); frame.stack_top = nsp.index(arena_ptr); }
            54 | 56 | 58 => { let nsp = hot_ops::op_istore(frame, arena_ptr, hot_ops::Sp::at(arena_ptr, sp0), index); frame.stack_top = nsp.index(arena_ptr); }
            55 | 57 => { let nsp = hot_ops::op_lstore(frame, arena_ptr, hot_ops::Sp::at(arena_ptr, sp0), index); frame.stack_top = nsp.index(arena_ptr); }
            // ret
            169 => frame.pc = frame.get_local_val(self.arena.buf(), index).as_int() as usize,
            132 => {
                let constant = match self.frames.last_mut().unwrap().read_ju2() {
                    Ok(v) => v as i16,
                    Err(e) => { let exc = self.report_to_exception(&e); self.pending_exception = Some(exc.0); return; }
                };
                let frame = self.frames.last_mut().unwrap();
                let buf = self.arena.buf_mut();
                let val = frame.get_local_val(buf, index).as_int();
                frame.set_local(buf, index, types::Slot::int(val + constant as i32));
            }
            _ => {
                let e = eyre!("WIDE: unsupported opcode {}", wide_op);
                let exc = self.report_to_exception(&e);
                self.pending_exception = Some(exc.0);
            }
        };
    }

    /// INSTANCEOF cold fallback: non-null object needs type check.
    #[inline(never)]
    pub(crate) fn cold_instanceof(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_instanceof();
    }

    /// CHECKCAST cold fallback: non-null object needs type check.
    #[inline(never)]
    pub(crate) fn cold_checkcast(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_checkcast();
    }

    /// LDCW cold fallback.
    #[inline(never)]
    pub(crate) fn cold_ldcw(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_ldcw();
    }

    /// LDC cold fallback: String/Class constants need heap allocation.
    #[inline(never)]
    pub(crate) fn cold_ldc(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_ldc();
    }

    /// PUTSTATIC cold fallback: cache missed, delegate to full exec_putstatic.
    #[inline(never)]
    pub(crate) fn cold_putstatic(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_putstatic();
    }

    /// GETSTATIC cold fallback: cache missed, delegate to full exec_getstatic.
    #[inline(never)]
    pub(crate) fn cold_getstatic(&mut self, pc: usize, _min_frames: usize) {
        self.frames.last_mut().unwrap().last_opcode_pc = pc;
        self.exec_getstatic();
    }
}
