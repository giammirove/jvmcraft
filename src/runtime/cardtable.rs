//! Card table and the post-write barrier (HotSpot gc/shared/cardTable.hpp,
//! cardTableBarrierSet.hpp): one byte per 512-byte card of heap. Every store of
//! a reference into an object marks the card of the stored-to slot, so a young
//! collection finds the old-to-young references without walking the old
//! generation.
//!
//! HotSpot biases one table over its single reserved heap (`byte_map_base`).
//! Several VMs can live in this process (the tests), each with its own
//! reservations, so the table is biased over the whole user address space
//! instead; only the bytes covering a heap are ever touched.
//!
//! A fresh mapping reads as zero, so clean is 0 and dirty 1 (HotSpot: 0xff / 0).

pub const CARD_SHIFT: usize = 9;
pub const CARD_BYTES: usize = 1 << CARD_SHIFT;
pub const CLEAN: u8 = 0;
pub const DIRTY: u8 = 1;

mod imp {
    use super::*;
    use std::sync::atomic::{AtomicPtr, Ordering};

    /// User addresses are below 2^47 (x86-64 without LA57 hints, macOS arm64).
    const ADDRESS_BITS: usize = 47;

    static BASE: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

    /// Map the table. Every heap does this before its first allocation.
    pub fn init() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let len = 1usize << (ADDRESS_BITS - CARD_SHIFT);
            let p = unsafe {
                libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE, -1, 0)
            };
            assert!(p != libc::MAP_FAILED, "cannot reserve the card table: {}", std::io::Error::last_os_error());
            #[cfg(target_os = "linux")]
            unsafe { libc::madvise(p, len, libc::MADV_DONTDUMP); }
            BASE.store(p as *mut u8, Ordering::Release);
        });
    }

    /// The card byte covering address 0, for compiled code.
    #[cfg(jit)]
    pub(crate) fn byte_map_base() -> usize { BASE.load(Ordering::Relaxed) as usize }

    /// The card byte covering `addr`.
    #[inline(always)]
    pub fn byte_for(addr: usize) -> *mut u8 {
        // SAFETY of later derefs: `addr` is a heap address, below 2^ADDRESS_BITS.
        BASE.load(Ordering::Relaxed).wrapping_add(addr >> CARD_SHIFT)
    }

    /// The post-write barrier of a reference store to `slot`
    /// (CardTableBarrierSet::write_ref_field_post): an unconditional mark.
    /// Collections run with the world stopped, so the mark needs no ordering of
    /// its own with the store.
    #[inline(always)]
    pub fn mark<T>(slot: *const T) {
        unsafe { *byte_for(slot as usize) = DIRTY; }
    }

    /// The barrier of a bulk store of `n` references
    /// (CardTableBarrierSet::write_ref_array_work).
    pub fn mark_range<T>(start: *const T, n: usize) {
        if n == 0 { return; }
        let first = byte_for(start as usize);
        let last = byte_for(start as usize + (n - 1) * std::mem::size_of::<T>());
        unsafe { std::ptr::write_bytes(first, DIRTY, last as usize - first as usize + 1); }
    }
}


pub use imp::*;
