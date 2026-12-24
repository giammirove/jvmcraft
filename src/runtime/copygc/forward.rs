//! Forwarding-pointer mechanism for the copying collector. When an object is
//! evacuated from from-space to to-space, its OLD header is overwritten with a
//! forwarding record so any later reference to the old address can be updated to
//! the new one (HotSpot's `markWord` forwardee, adapted to our flat `Oop`).
//!
//! Encoding: the dead object's klass word holds the new address, compressed, and
//! its mark word `FORWARDED`. Both lock bits are set in that (markWord::marked_value),
//! which no live object has. An ambiguous root can point into the middle of an
//! object, though, where any word may be so.

use crate::runtime::compressed_oops::NarrowOop;
use crate::runtime::types::{Oop, KlassPtr};
use crate::utils::ju4;

/// The mark word of a forwarded (already-evacuated) object.
pub const FORWARDED: u32 = u32::MAX;

/// True if the object at `oop_ptr` has already been evacuated (forwarded).
#[inline]
pub fn is_forwarded(oop_ptr: *const Oop) -> bool {
    unsafe { (*oop_ptr).mark() == FORWARDED }
}

/// Read the forwardee (new address) of an already-forwarded object.
#[inline]
pub fn forwardee(oop_ptr: *const Oop) -> ju4 {
    debug_assert!(is_forwarded(oop_ptr));
    unsafe { NarrowOop((*oop_ptr).klass.0).as_ref() }
}

/// Install a forwarding record at `old` pointing to `new_addr`. Overwrites the
/// dead old header.
#[inline]
pub fn set_forwarded(old: *mut Oop, new_addr: ju4) {
    unsafe {
        (*old).klass = KlassPtr(NarrowOop::encode(new_addr).0);
        (*old).hash.store(FORWARDED, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_forward_roundtrip() {
        let mut header = Oop::new(KlassPtr(0xDEA0), 42, 7);
        let p = &mut header as *mut Oop;
        assert!(!is_forwarded(p));
        set_forwarded(p, 0x12340);
        assert!(is_forwarded(p));
        assert_eq!(forwardee(p), 0x12340);
        // The rest of the dead copy is as it was.
        assert_eq!(header.len, 42);
    }

    #[test]
    fn test_live_object_not_forwarded() {
        let header = Oop::new(KlassPtr(0x1000), 258, 99);
        assert!(!is_forwarded(&header as *const Oop));
        // Locked, with an identity hash.
        let header = Oop::new(KlassPtr(0x1000), 258, Oop::INFLATED | Oop::AGE_MASK | Oop::HASH_MASK);
        assert!(!is_forwarded(&header as *const Oop));
    }
}
