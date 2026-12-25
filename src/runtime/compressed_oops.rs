//! Compressed references (HotSpot oops/compressedOops.hpp).
//!
//! A reference in the heap takes 32 bits: the object's address shifted right by
//! the object alignment, or for WebAssembly, where every address has 32 bits, the
//! address itself (HotSpot's unscaled mode). Every other heap lies below `ENCODING_HEAP_MAX`, HotSpot's
//! zero-based mode, so there is no base to add and nothing to look up: decoding
//! is a shift, whichever VM of the process (the tests run several) the heap
//! belongs to. On the operand stack, in locals and in roots a reference is the
//! full address.

use super::types::Slot;
use crate::os_memory::{self, Access};
use crate::utils::ju4;

/// LogMinObjAlignmentInBytes: objects take a number of 8-byte slots.
pub const LOG_ALIGNMENT: u32 = 3;
/// CompressedOops::shift
pub const SHIFT: u32 = if cfg!(target_family = "wasm") { 0 } else { LOG_ALIGNMENT };

/// OopEncodingHeapMax: the addresses 32 bits can encode. WebAssembly has fewer.
#[cfg(target_pointer_width = "64")]
pub const ENCODING_HEAP_MAX: usize = (u32::MAX as usize + 1) << SHIFT;
#[cfg(target_pointer_width = "32")]
pub const ENCODING_HEAP_MAX: usize = usize::MAX;

/// HeapBaseMinAddress: below it is left to the C heap (brk) and to low mappings.
const HEAP_BASE_MIN_ADDRESS: usize = if cfg!(target_family = "wasm") { 0 } else { 2 << 30 };

/// narrowOop: a reference as stored in the heap. 0 is null.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct NarrowOop(pub u32);

impl NarrowOop {
    /// CompressedOops::encode. `addr` is null or an object's address.
    #[inline(always)]
    pub fn encode(addr: ju4) -> Self {
        debug_assert!((addr as usize) < ENCODING_HEAP_MAX && addr & ((1 << LOG_ALIGNMENT) - 1) == 0,
            "not a heap address: {addr:#x}");
        NarrowOop((addr >> SHIFT) as u32)
    }

    /// CompressedOops::decode.
    #[inline(always)]
    pub fn as_ref(self) -> ju4 { (self.0 as ju4) << SHIFT }

    #[inline(always)]
    pub fn is_null(self) -> bool { self.0 == 0 }

    /// The reference as a stack value.
    #[inline(always)]
    pub fn slot(self) -> Slot { Slot::obj_ref(self.as_ref()) }
}

/// Reserve `len` bytes of address space for a heap where compressed references
/// can point (ReservedHeapSpace::initialize_compressed_heap): try addresses from
/// HeapBaseMinAddress up until the system grants one.
pub(crate) fn reserve_heap(len: usize, access: Access) -> usize {
    const STEP: usize = 64 << 20;
    let mut at = HEAP_BASE_MIN_ADDRESS;
    while at <= ENCODING_HEAP_MAX - len {
        // The system may return another address (os::attempt_reserve_memory_at).
        match os_memory::reserve(at, len, access) {
            Some(p) if p >= HEAP_BASE_MIN_ADDRESS && p <= ENCODING_HEAP_MAX - len => return p,
            // SAFETY: just reserved.
            Some(p) => unsafe { os_memory::release(p, len) },
            None if cfg!(target_family = "wasm") => break,
            None => {}
        }
        at += STEP;
    }
    panic!("Could not reserve enough space for object heap: {} MB below {} GB. Lower the maximum heap size (-Xmx).",
        len >> 20, ENCODING_HEAP_MAX >> 30);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_decode() {
        for addr in [0, 16, 2 << 30, 5 << 30, ENCODING_HEAP_MAX as ju4 - 16] {
            assert_eq!(NarrowOop::encode(addr).as_ref(), addr);
        }
        assert!(NarrowOop::encode(0).is_null());
    }

    #[test]
    fn test_reservations_are_low_and_disjoint() {
        let len = 100 << 20;
        let a = reserve_heap(len, Access::None);
        let b = reserve_heap(len, Access::None);
        assert!(a + len <= b || b + len <= a);
        for p in [a, b] {
            assert!(p >= HEAP_BASE_MIN_ADDRESS && p + len <= ENCODING_HEAP_MAX);
            unsafe { os_memory::release(p, len); }
        }
    }
}
