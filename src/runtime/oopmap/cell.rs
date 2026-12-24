//! `CellTypeState` — the abstract value lattice for the GenerateOopMap dataflow.
//!
//! 1:1 port of HotSpot `src/hotspot/share/oops/generateOopMap.{hpp,cpp}`'s
//! `CellTypeState`. Each abstract-interpreter cell (one local var or one operand
//! stack slot) holds a `CellTypeState` describing what the slot may contain at a
//! given bytecode index: uninitialized, a reference (oop), a value (primitive),
//! or a return address (from `jsr`). The GC oop map for a BCI is read off the
//! `ref` cells.
//!
//! Bit layout (matches HotSpot exactly — see generateOopMap.hpp):
//!   The 32-bit `_state` splits into a 4-bit BITS portion (top nibble) and a
//!   28-bit INFO portion. BITS records WHICH kinds the cell can be (uninit/ref/
//!   val/addr — a lattice, so a cell can "be" several after a merge). INFO holds
//!   either a conflict marker (all-ones = "top") or kind-specific data (a ret
//!   address bci, or a ref's slot/line/lock encoding).

/// Bits [0, n) set.
#[inline(always)]
const fn right_n_bits(n: u32) -> u32 {
    if n == 0 { 0 } else if n >= 32 { u32::MAX } else { (1u32 << n) - 1 }
}
/// Single bit n.
#[inline(always)]
const fn nth_bit(n: u32) -> u32 { 1u32 << n }

// Masks separating the BITS and INFO portions.
const INFO_MASK: u32 = right_n_bits(28);
const BITS_MASK: u32 = !INFO_MASK;

// BITS portion (which kinds the cell can be).
const UNINIT_BIT: u32 = nth_bit(31);
const REF_BIT: u32 = nth_bit(30);
const VAL_BIT: u32 = nth_bit(29);
const ADDR_BIT: u32 = nth_bit(28);
const LIVE_BITS_MASK: u32 = BITS_MASK & !UNINIT_BIT;

// INFO portion.
const TOP_INFO_BIT: u32 = nth_bit(27);
const NOT_BOTTOM_INFO_BIT: u32 = nth_bit(26);
const INFO_DATA_MASK: u32 = right_n_bits(26);
const INFO_CONFLICT: u32 = INFO_MASK;

// Reference INFO encoding.
const REF_NOT_LOCK_BIT: u32 = nth_bit(25); // 0 if this ref is locked as a monitor
const REF_SLOT_BIT: u32 = nth_bit(24); // 1 if a "slot" ref, 0 if a "line" ref
const REF_DATA_MASK: u32 = right_n_bits(24);

/// Abstract type of one interpreter cell. `Copy` (it's a single u32), matching
/// HotSpot's deliberate avoidance of a constructor for array-friendliness.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellTypeState {
    state: u32,
}

impl CellTypeState {
    #[inline(always)]
    pub const fn make_any(state: u32) -> Self {
        CellTypeState { state }
    }

    #[inline(always)]
    pub const fn make_bottom() -> Self {
        Self::make_any(0)
    }

    #[inline(always)]
    pub const fn make_top() -> Self {
        Self::make_any(u32::MAX)
    }

    /// A return address (from `jsr`) carrying its target bci.
    #[inline(always)]
    pub fn make_addr(bci: i32) -> Self {
        debug_assert!(bci >= 0 && (bci as u32) < INFO_DATA_MASK, "ret addr out of range");
        Self::make_any(ADDR_BIT | NOT_BOTTOM_INFO_BIT | (bci as u32 & INFO_DATA_MASK))
    }

    /// A reference identified by its slot number (used when merging two
    /// different refs at a control-flow join — see `merge`).
    #[inline(always)]
    pub fn make_slot_ref(slot_num: usize) -> Self {
        debug_assert!((slot_num as u32) < REF_DATA_MASK, "slot out of range");
        Self::make_any(
            REF_BIT | NOT_BOTTOM_INFO_BIT | REF_NOT_LOCK_BIT | REF_SLOT_BIT
                | (slot_num as u32 & REF_DATA_MASK),
        )
    }

    /// A reference identified by the bci that produced it (a "line" ref).
    #[inline(always)]
    pub fn make_line_ref(bci: i32) -> Self {
        debug_assert!(bci >= 0 && (bci as u32) < REF_DATA_MASK, "line out of range");
        Self::make_any(REF_BIT | NOT_BOTTOM_INFO_BIT | REF_NOT_LOCK_BIT | (bci as u32 & REF_DATA_MASK))
    }

    /// A reference held as a monitor lock (ref_not_lock bit cleared).
    #[inline(always)]
    pub fn make_lock_ref(bci: i32) -> Self {
        debug_assert!(bci >= 0 && (bci as u32) < REF_DATA_MASK, "line out of range");
        Self::make_any(REF_BIT | NOT_BOTTOM_INFO_BIT | (bci as u32 & REF_DATA_MASK))
    }

    // ─── Query methods (1:1 with HotSpot) ────────────────────────────────────

    #[inline(always)]
    pub fn is_bottom(&self) -> bool { self.state == 0 }
    #[inline(always)]
    pub fn is_live(&self) -> bool { (self.state & LIVE_BITS_MASK) != 0 }

    pub fn is_valid_state(&self) -> bool {
        // Uninit and value cells must contain no data in their info field.
        if (self.can_be_uninit() || self.can_be_value()) && !self.is_info_top() {
            return false;
        }
        // The top bit is only set when all info bits are set.
        if self.is_info_top() && (self.state & INFO_MASK) != INFO_MASK {
            return false;
        }
        // not_bottom_bit must be set when any other info bit is set.
        if self.is_info_bottom() && (self.state & INFO_MASK) != 0 {
            return false;
        }
        true
    }

    #[inline(always)]
    pub fn is_address(&self) -> bool { (self.state & BITS_MASK) == ADDR_BIT }
    #[inline(always)]
    pub fn is_reference(&self) -> bool { (self.state & BITS_MASK) == REF_BIT }
    #[inline(always)]
    pub fn is_value(&self) -> bool { (self.state & BITS_MASK) == VAL_BIT }
    #[inline(always)]
    pub fn is_uninit(&self) -> bool { (self.state & BITS_MASK) == UNINIT_BIT }

    #[inline(always)]
    pub fn can_be_address(&self) -> bool { (self.state & ADDR_BIT) != 0 }
    #[inline(always)]
    pub fn can_be_reference(&self) -> bool { (self.state & REF_BIT) != 0 }
    #[inline(always)]
    pub fn can_be_value(&self) -> bool { (self.state & VAL_BIT) != 0 }
    #[inline(always)]
    pub fn can_be_uninit(&self) -> bool { (self.state & UNINIT_BIT) != 0 }

    #[inline(always)]
    pub fn is_info_bottom(&self) -> bool { (self.state & NOT_BOTTOM_INFO_BIT) == 0 }
    #[inline(always)]
    pub fn is_info_top(&self) -> bool { (self.state & TOP_INFO_BIT) != 0 }

    pub fn get_info(&self) -> u32 {
        debug_assert!(!self.is_info_top() && !self.is_info_bottom(),
            "top/bottom info has no data");
        self.state & INFO_DATA_MASK
    }

    #[inline(always)]
    pub fn is_good_address(&self) -> bool { self.is_address() && !self.is_info_top() }

    #[inline(always)]
    pub fn is_lock_reference(&self) -> bool {
        (self.state & (BITS_MASK | TOP_INFO_BIT | REF_NOT_LOCK_BIT)) == REF_BIT
    }
    #[inline(always)]
    pub fn is_nonlock_reference(&self) -> bool {
        (self.state & (BITS_MASK | TOP_INFO_BIT | REF_NOT_LOCK_BIT)) == (REF_BIT | REF_NOT_LOCK_BIT)
    }

    #[inline(always)]
    pub fn equal(&self, a: CellTypeState) -> bool { self.state == a.state }
    #[inline(always)]
    pub fn equal_kind(&self, a: CellTypeState) -> bool {
        (self.state & BITS_MASK) == (a.state & BITS_MASK)
    }

    /// Merge `self` with `cts` at control-flow join for cell `slot`. 1:1 with
    /// `CellTypeState::merge`. Caller guarantees neither is bottom.
    pub fn merge(&self, cts: CellTypeState, slot: usize) -> CellTypeState {
        debug_assert!(!self.is_bottom() && !cts.is_bottom(),
            "merge of bottom values is handled elsewhere");

        let mut result = CellTypeState { state: self.state | cts.state };

        // If the top bit is set, no more work needed.
        if !result.is_info_top() {
            debug_assert!(result.can_be_address() || result.can_be_reference(),
                "only addresses and references have non-top info");
            if !self.equal(cts) {
                // The two merged values differ → raise to top.
                if result.is_reference() {
                    result = CellTypeState::make_slot_ref(slot);
                } else {
                    result.state |= INFO_CONFLICT;
                }
            }
        }
        debug_assert!(result.is_valid_state(), "CTS merge must maintain legal state");
        result
    }

    /// Single-char rendering (matches HotSpot `to_char`), for debug dumps.
    pub fn to_char(self) -> char {
        if self.can_be_reference() {
            if self.can_be_value() || self.can_be_address() { '#' } else { 'r' }
        } else if self.can_be_value() {
            if self.can_be_address() { '#' } else { 'v' }
        } else if self.can_be_address() {
            '0' // simplified: HotSpot prints the ret-addr bci digit
        } else if self.can_be_uninit() {
            '.'
        } else {
            '@'
        }
    }
}

// Commonly-used constants (HotSpot's CellTypeState::bottom/uninit/ref/value/...).
impl CellTypeState {
    pub const BOTTOM: CellTypeState = CellTypeState { state: 0 };
    pub const UNINIT: CellTypeState = CellTypeState { state: UNINIT_BIT | INFO_CONFLICT };
    pub const REF: CellTypeState = CellTypeState { state: REF_BIT };
    pub const VALUE: CellTypeState = CellTypeState { state: VAL_BIT | INFO_CONFLICT };
    pub const REF_CONFLICT: CellTypeState = CellTypeState { state: REF_BIT | INFO_CONFLICT };
    pub const ADDR_CONFLICT: CellTypeState = CellTypeState { state: ADDR_BIT | INFO_CONFLICT };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_kinds() {
        assert!(CellTypeState::REF.is_reference());
        assert!(CellTypeState::REF.can_be_reference());
        assert!(!CellTypeState::REF.is_value());
        assert!(CellTypeState::VALUE.is_value());
        assert!(CellTypeState::UNINIT.is_uninit());
        assert!(CellTypeState::BOTTOM.is_bottom());
        assert!(!CellTypeState::BOTTOM.is_live());
        assert!(CellTypeState::REF.is_live());
        assert!(CellTypeState::VALUE.is_live());
    }

    #[test]
    fn test_constants_valid() {
        for cts in [
            CellTypeState::BOTTOM, CellTypeState::UNINIT, CellTypeState::REF,
            CellTypeState::VALUE, CellTypeState::REF_CONFLICT, CellTypeState::ADDR_CONFLICT,
        ] {
            assert!(cts.is_valid_state(), "{:?} should be a valid state", cts);
        }
    }

    #[test]
    fn test_ref_constructors() {
        let sr = CellTypeState::make_slot_ref(5);
        assert!(sr.is_reference() && sr.is_nonlock_reference());
        assert!(sr.is_valid_state());
        let lr = CellTypeState::make_line_ref(7);
        assert!(lr.is_reference() && lr.is_nonlock_reference());
        let lock = CellTypeState::make_lock_ref(3);
        assert!(lock.is_reference() && lock.is_lock_reference());
        assert_eq!(lock.get_info(), 3);
    }

    #[test]
    fn test_addr_constructor() {
        let a = CellTypeState::make_addr(42);
        assert!(a.is_address() && a.is_good_address());
        assert_eq!(a.get_info(), 42);
        assert!(a.is_valid_state());
    }

    #[test]
    fn test_merge_same_ref_is_identity() {
        // Merging identical line-refs keeps the value (no conflict raised).
        let r = CellTypeState::make_line_ref(4);
        let m = r.merge(r, 0);
        assert!(m.is_reference());
        assert!(m.equal(r));
    }

    #[test]
    fn test_merge_different_refs_raises_to_slot_ref() {
        // Two different refs merge to a slot-ref for the cell (still a reference,
        // so the GC still treats the slot as an oop — the key invariant).
        let a = CellTypeState::make_line_ref(4);
        let b = CellTypeState::make_line_ref(9);
        let m = a.merge(b, 11);
        assert!(m.is_reference(), "ref+ref merge stays a reference");
        assert!(m.equal(CellTypeState::make_slot_ref(11)));
    }

    #[test]
    fn test_merge_value_conflict() {
        // value + value(different info) → raise info to conflict, stays a value.
        let a = CellTypeState::VALUE;
        let b = CellTypeState::VALUE;
        let m = a.merge(b, 0);
        assert!(m.is_value());
    }

    #[test]
    fn test_merge_ref_and_value_is_top_kind() {
        // ref merged with value: BITS get both bits set → neither is_reference nor
        // is_value (it's a "can be either" cell). GC must be conservative; HotSpot
        // treats only pure references as oops, so this cell is NOT a definite oop.
        let m = CellTypeState::REF.merge(CellTypeState::VALUE, 0);
        assert!(m.can_be_reference() && m.can_be_value());
        assert!(!m.is_reference(), "mixed ref/value is not a definite reference");
    }
}
