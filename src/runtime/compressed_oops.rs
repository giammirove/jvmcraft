//! Compressed references (HotSpot oops/compressedOops.hpp).
//!
//! A reference in the heap takes 32 bits: the object's address shifted right by
//! the object alignment. Every heap lies below `ENCODING_HEAP_MAX`, HotSpot's
//! zero-based mode, so there is no base to add and nothing to look up: decoding
//! is a shift, whichever VM of the process (the tests run several) the heap
//! belongs to. On the operand stack, in locals and in roots a reference is the
//! full address.

use super::types::Slot;
use crate::utils::ju4;

/// LogMinObjAlignmentInBytes: objects take a number of 8-byte slots.
pub const SHIFT: u32 = 3;

/// OopEncodingHeapMax: the addresses 32 bits can encode.
pub const ENCODING_HEAP_MAX: usize = (u32::MAX as usize + 1) << SHIFT;

/// HeapBaseMinAddress: below it is left to the C heap (brk) and to low mappings.
const HEAP_BASE_MIN_ADDRESS: usize = 2 << 30;

/// narrowOop: a reference as stored in the heap. 0 is null.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct NarrowOop(pub u32);

impl NarrowOop {
    /// CompressedOops::encode. `addr` is null or an object's address.
    #[inline(always)]
    pub fn encode(addr: ju4) -> Self {
        debug_assert!((addr as usize) < ENCODING_HEAP_MAX && addr & ((1 << SHIFT) - 1) == 0,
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
pub fn reserve_heap(len: usize, prot: libc::c_int) -> usize {
    const STEP: usize = 64 << 20;
    let mut at = HEAP_BASE_MIN_ADDRESS;
    while at + len <= ENCODING_HEAP_MAX {
        // The address is only a hint, so nothing already mapped is replaced; the
        // system may return another one (os::attempt_reserve_memory_at).
        let p = unsafe {
            libc::mmap(at as *mut libc::c_void, len, prot,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE, -1, 0)
        };
        if p != libc::MAP_FAILED {
            if p as usize >= HEAP_BASE_MIN_ADDRESS && p as usize + len <= ENCODING_HEAP_MAX { return p as usize; }
            unsafe { libc::munmap(p, len); }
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
        let a = reserve_heap(len, libc::PROT_NONE);
        let b = reserve_heap(len, libc::PROT_NONE);
        assert!(a + len <= b || b + len <= a);
        for p in [a, b] {
            assert!(p >= HEAP_BASE_MIN_ADDRESS && p + len <= ENCODING_HEAP_MAX);
            unsafe { libc::munmap(p as *mut libc::c_void, len); }
        }
    }
}
