//! System.arraycopy where there is nothing to throw and nothing to look up (HotSpot's
//! StubRoutines::generic_arraycopy), for the interpreter and for compiled code.

use super::cardtable::mark_range;
use super::compressed_oops::NarrowOop;
use super::jvm::JavaThread;
use super::types::{ElemType, Oop};
use crate::class_loader::class_file::ClassFile;
use crate::utils::ju4;
use std::sync::atomic::Ordering;

/// Whether all that an array of class `from` can hold fits in one of class `to`. False if
/// that isn't known yet as well.
fn is_assignable(from: &ClassFile, to: &ClassFile) -> bool {
    if from.array_elem != ElemType::Ref || to.array_elem != ElemType::Ref { return from.array_elem == to.array_elem; }
    if std::ptr::eq(from, to) { return true; }
    // SAFETY: null, or a class, which stays as long as the VM.
    let element = |array: &ClassFile| unsafe { array.element_klass.load(Ordering::Acquire).as_ref() };
    let (Some(sub), Some(sup)) = (element(from), element(to)) else { return false };
    if std::ptr::eq(sub, sup) { return true; }
    if sup.is_array_klass || sub.super_depth_if_built().is_none() { return false; }
    sup.super_depth_if_built().is_some_and(|depth| sub.is_subtype_of(sup, depth))
}

/// StubRoutines::oop_arraycopy: `count` references, which the arrays have and can have.
#[cfg(jit)]
pub(crate) extern "C" fn copy_references(to: *mut NarrowOop, from: *const NarrowOop, count: usize) {
    // SAFETY: elements of the two arrays, which can be the same.
    unsafe { std::ptr::copy(from, to, count); }
    mark_range(to, count);
}

/// The references are null or live objects. Returns 0 if nothing was copied: the native
/// method finds out why. The thread is there for the others to be in the registers that
/// they are in for a call of the method from compiled code.
pub(crate) extern "C" fn generic_arraycopy(_thread: &JavaThread, src: ju4, src_pos: i32, dst: ju4, dst_pos: i32, length: i32) -> i32 {
    if src == 0 || dst == 0 { return 0; }
    // SAFETY: see above.
    let (from, to) = unsafe { (&*(src as *const Oop), &*(dst as *const Oop)) };
    let (Some(from_class), Some(to_class)) = (from.klass.get(), to.klass.get()) else { return 0 };
    if !from_class.is_array_klass || !to_class.is_array_klass || !is_assignable(from_class, to_class) { return 0; }
    // The sum of two that aren't negative fits.
    let is_range = |pos: i32, array: &Oop| pos as u32 + length as u32 <= array.len;
    if (src_pos | dst_pos | length) < 0 || !is_range(src_pos, from) || !is_range(dst_pos, to) { return 0; }
    let shift = from_class.array_elem.log2_size();
    // SAFETY: elements of the two arrays, which can be the same.
    unsafe {
        let from = Oop::elements(src, from_class.array_elem).add((src_pos as usize) << shift);
        let to = Oop::elements(dst, from_class.array_elem).add((dst_pos as usize) << shift);
        std::ptr::copy(from, to, (length as usize) << shift);
        if from_class.array_elem == ElemType::Ref { mark_range(to as *const NarrowOop, length as usize); }
    }
    1
}
