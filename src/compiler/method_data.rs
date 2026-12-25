//! What a method did so far, bytecode by bytecode (HotSpot's MethodData): C1's code counts
//! at level 3, and C2 reads it.
//!
//! Threads count without synchronization, as in HotSpot: lost counts don't matter.
//!
//! Unlike there, the profile of a bytecode has no header among the cells, and no
//! displacements: those are for an interpreter that walks along the profile.

use super::ci::bytecode_stream::{Bytecode, BytecodeStream};
use super::policy::InvocationCounter;
use super::runtime::vm_calls::TrapReason;
use crate::class_loader::class_file::ClassFile;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU16, Ordering};

/// -XX:TypeProfileWidth: for so many receiver classes there is a count of their own. For WebAssembly as many as Graal
/// has: see `call_for_receivers`.
pub(crate) const TYPE_PROFILE_WIDTH: usize = if cfg!(target_family = "wasm") { 8 } else { 2 };

/// The cells of a `ProfileKind::ReceiverType`: a class and its count for each row, and BitData::null_seen.
pub(crate) const fn row_cells(row: usize) -> (usize, usize) { (1 + 2 * row, 2 + 2 * row) }
pub(crate) const NULL_SEEN_CELL: usize = 1 + 2 * TYPE_PROFILE_WIDTH;

/// -XX:PerBytecodeTrapLimit and -XX:PerMethodTrapLimit
const PER_BYTECODE_TRAP_LIMIT: u32 = 4;
const PER_METHOD_TRAP_LIMIT: u32 = 100;
/// Among the traps at a bytecode: code was thrown away for one (trap_state_is_recompiled).
const RECOMPILED: u16 = 1 << 15;

/// What is counted for a bytecode, one cell each.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileKind {
    /// CounterData: calls that need no receiver class.
    Counter,
    /// ReceiverTypeData and VirtualCallData: a count, and then pairs of a class and its count.
    /// For a call the first counts receivers of other classes. For a type check it counts
    /// objects of other classes too. The last cell isn't zero if a type check has seen null.
    ReceiverType,
    /// JumpData
    Jump,
    /// BranchData: taken, not taken.
    Branch,
    /// MultiBranchData: the default, and then the cases in the order of the bytecode.
    MultiBranch { cases: usize },
}

impl ProfileKind {
    /// MethodData::initialize_data
    fn of(b: &Bytecode) -> Option<Self> {
        Some(match b.op {
            // aastore, checkcast, instanceof, invokevirtual, invokeinterface
            0x53 | 0xc0 | 0xc1 | 0xb6 | 0xb9 => ProfileKind::ReceiverType,
            // invokespecial, invokestatic, invokedynamic
            0xb7 | 0xb8 | 0xba => ProfileKind::Counter,
            // goto, goto_w
            0xa7 | 0xc8 => ProfileKind::Jump,
            // ifeq to if_acmpne, ifnull, ifnonnull
            0x99..=0xa6 | 0xc6 | 0xc7 => ProfileKind::Branch,
            0xaa | 0xab => ProfileKind::MultiBranch { cases: Self::cases(b)? },
            _ => return None,
        })
    }
    /// Of a tableswitch or lookupswitch.
    fn cases(b: &Bytecode) -> Option<usize> {
        let word = |n| Self::switch_word(b, n);
        let count = if b.op == 0xaa { word(2)? as i64 - word(1)? as i64 + 1 } else { word(1)? as i64 };
        usize::try_from(count).ok()
    }
    /// The case that a key goes to, or None if that is the default.
    fn case_of(b: &Bytecode, key: i32) -> Option<usize> {
        let cases = Self::cases(b)?;
        if b.op == 0xab { return (0..cases).find(|&i| Self::switch_word(b, 2 + 2 * i) == Some(key)); }
        usize::try_from(key as i64 - Self::switch_word(b, 1)? as i64).ok().filter(|&i| i < cases)
    }
    /// What follows the opcode, from the default on.
    fn switch_word(b: &Bytecode, n: usize) -> Option<i32> {
        let at = (b.bci + 1).next_multiple_of(4) - (b.bci + 1) + 4 * n;
        Some(i32::from_be_bytes(b.operands.get(at..at + 4)?.try_into().ok()?))
    }
    fn cells(self) -> usize {
        match self {
            ProfileKind::Counter | ProfileKind::Jump => 1,
            ProfileKind::Branch => 2,
            ProfileKind::ReceiverType => NULL_SEEN_CELL + 1,
            ProfileKind::MultiBranch { cases } => 1 + cases,
        }
    }
}

/// Where the profile of a bytecode is.
#[derive(Debug)]
struct Entry {
    bci: usize,
    kind: ProfileKind,
    first: usize,
    /// DataLayout::trap_state: a bit for each reason that code went back to the interpreter here.
    traps: AtomicU16,
}

#[derive(Default)]
pub(crate) struct MethodData {
    /// Calls and jumps back in code of level 3.
    pub(crate) invocations: InvocationCounter,
    pub(crate) backedges: InvocationCounter,
    /// Both, when the profile was last found to be too old (MethodData::reset_start_counters).
    start: [AtomicU32; 2],
    /// By ascending bci.
    entries: Box<[Entry]>,
    cells: Box<[AtomicU64]>,
    /// By reason (MethodData::_trap_hist).
    trap_counts: [AtomicU32; TrapReason::ALL.len()],
    /// The traps at bytecodes without a profile (MethodData::extra_data).
    other_traps: Mutex<BTreeMap<usize, u16>>,
}

/// The profile of one bytecode (ciProfileData).
#[derive(Copy, Clone)]
pub(crate) struct Profile<'a> {
    pub(crate) kind: ProfileKind,
    cells: &'a [AtomicU64],
}

impl MethodData {
    pub(crate) fn new(code: &[u8]) -> Self {
        let mut size = 0;
        let entries = BytecodeStream::new(code).filter_map(|b| {
            let kind = ProfileKind::of(&b)?;
            let first = size;
            size += kind.cells();
            Some(Entry { bci: b.bci, kind, first, traps: AtomicU16::new(0) })
        }).collect();
        MethodData { entries, cells: std::iter::repeat_with(AtomicU64::default).take(size).collect(), ..Default::default() }
    }

    fn entry(&self, bci: usize) -> Option<&Entry> {
        self.entries.binary_search_by_key(&bci, |e| e.bci).ok().map(|i| &self.entries[i])
    }
    /// MethodData::bci_to_data
    pub(crate) fn at(&self, bci: usize) -> Option<Profile<'_>> {
        let e = self.entry(bci)?;
        Some(Profile { kind: e.kind, cells: &self.cells[e.first..e.first + e.kind.cells()] })
    }

    /// MethodData::would_profile: whether there is something to learn.
    pub(crate) fn would_profile(&self) -> bool { self.entries.iter().any(|e| e.kind != ProfileKind::Jump) }

    /// MethodData::invocation_count_delta and backedge_count_delta
    pub(crate) fn new_counts(&self) -> (u32, u32) {
        let [i, b] = [(&self.invocations, &self.start[0]), (&self.backedges, &self.start[1])].map(|(counter, start)| {
            // Too many to say.
            if counter.count() == InvocationCounter::LIMIT { return InvocationCounter::LIMIT; }
            counter.count().saturating_sub(start.load(Ordering::Relaxed))
        });
        (i, b)
    }
    /// CompilationPolicy::reprofile: the method isn't profiled until it has run for a while again.
    pub(crate) fn reprofile(&self) {
        self.start[0].store(self.invocations.count(), Ordering::Relaxed);
        self.start[1].store(self.backedges.count(), Ordering::Relaxed);
    }

    /// Code went back to the interpreter here, and why (Deoptimization::uncommon_trap_inner):
    /// whether the code is wrong, and whether so is the profile.
    pub(crate) fn record_trap(&self, bci: usize, reason: TrapReason) -> (bool, bool) {
        if reason.is_harmless() { return (false, false); }
        let bit = 1 << reason as u8;
        let wrong = if reason.invalidates() { RECOMPILED } else { 0 };
        let before = match self.entry(bci) {
            Some(e) => e.traps.fetch_or(bit | wrong, Ordering::Relaxed),
            None => { let mut others = self.other_traps.lock(); let traps = others.entry(bci).or_default(); std::mem::replace(traps, *traps | bit | wrong) }
        };
        let count = self.trap_counts[reason as usize].fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let was_here = before & bit != 0;
        let is_wrong = reason.invalidates() || (was_here && count >= PER_BYTECODE_TRAP_LIMIT) || count >= PER_METHOD_TRAP_LIMIT;
        if is_wrong && wrong == 0 { self.set_recompiled(bci); }
        (is_wrong, reason.invalidates() || is_wrong && was_here && before & RECOMPILED != 0)
    }
    fn set_recompiled(&self, bci: usize) {
        match self.entry(bci) {
            Some(e) => { e.traps.fetch_or(RECOMPILED, Ordering::Relaxed); }
            None => *self.other_traps.lock().entry(bci).or_default() |= RECOMPILED,
        }
    }
    /// The interpreter goes on with this switch and the key, and doesn't count.
    pub(crate) fn count_case(&self, switch: &Bytecode, key: i32) {
        let Some(profile) = self.at(switch.bci).filter(|p| matches!(p.kind, ProfileKind::MultiBranch { .. })) else { return };
        let cell = ProfileKind::case_of(switch, key).map_or(0, |case| 1 + case);
        profile.cells[cell].fetch_add(1, Ordering::Relaxed);
    }
    /// The part of `has_too_many_traps` that is about the whole method.
    pub(crate) fn has_too_many_traps_in_all(&self, reason: TrapReason) -> bool {
        self.trap_counts[reason as usize].load(Ordering::Relaxed) >= PER_METHOD_TRAP_LIMIT
    }
    /// Compile::too_many_traps
    pub(crate) fn has_too_many_traps(&self, bci: usize, reason: TrapReason) -> bool {
        self.has_trap(bci, reason) || self.has_too_many_traps_in_all(reason)
    }
    /// MethodData::has_trap_at
    fn has_trap(&self, bci: usize, reason: TrapReason) -> bool {
        let traps = match self.entry(bci) {
            Some(e) => e.traps.load(Ordering::Relaxed),
            None => self.other_traps.lock().get(&bci).copied().unwrap_or(0),
        };
        traps & 1 << reason as u8 != 0
    }
}

impl<'a> Profile<'a> {
    fn cell(&self, i: usize) -> u64 { self.cells[i].load(Ordering::Relaxed) }
    /// Where compiled code counts. It lives as long as the MethodData.
    pub(crate) fn address(&self, i: usize) -> usize { self.cells[i].as_ptr() as usize }

    /// The first cell: see `ProfileKind`.
    pub(crate) fn count(&self) -> u64 { self.cell(0) }
    pub(crate) fn taken(&self) -> u64 {
        debug_assert!(matches!(self.kind, ProfileKind::Branch | ProfileKind::Jump));
        self.cell(0)
    }
    pub(crate) fn not_taken(&self) -> u64 {
        debug_assert_eq!(self.kind, ProfileKind::Branch);
        self.cell(1)
    }
    pub(crate) fn case_count(&self, case: usize) -> u64 {
        debug_assert!(matches!(self.kind, ProfileKind::MultiBranch { .. }));
        self.cell(1 + case)
    }

    fn rows(&self) -> Range<usize> { if self.kind == ProfileKind::ReceiverType { 0..TYPE_PROFILE_WIDTH } else { 0..0 } }
    pub(crate) fn null_seen(&self) -> bool { self.kind == ProfileKind::ReceiverType && self.cell(NULL_SEEN_CELL) != 0 }
    /// The classes seen, the most frequent first (ciCallProfile).
    pub(crate) fn receivers(&self) -> Vec<(&'a ClassFile, u64)> {
        let mut seen: Vec<_> = self.rows().filter_map(|row| {
            let (class, count) = row_cells(row);
            // SAFETY: null, or a class that compiled code stored. Classes stay as long as the VM.
            Some((unsafe { (self.cell(class) as *const ClassFile).as_ref() }?, self.cell(count)))
        }).collect();
        seen.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        seen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout() {
        // 0: iload_0, 1: ifeq 10, 4: aload_1, 5: invokevirtual, 8: nop, 9: nop,
        // 10: iload_0, 11: tableswitch 1..=3, 40: invokestatic, 43: goto 0
        let mut code = vec![0x1a, 0x99, 0, 9, 0x2b, 0xb6, 0, 1, 0, 0, 0x1a, 0xaa];
        for word in [29i32, 1, 3, 29, 29, 29] { code.extend(word.to_be_bytes()); }
        code.extend([0, 0, 0, 0, 0xb8, 0, 2, 0xa7, 0xff, 0xd5]);
        let data = MethodData::new(&code);
        let kinds: Vec<_> = data.entries.iter().map(|e| (e.bci, e.kind, e.first)).collect();
        assert_eq!(kinds, [(1, ProfileKind::Branch, 0), (5, ProfileKind::ReceiverType, 2), (11, ProfileKind::MultiBranch { cases: 3 }, 8),
            (40, ProfileKind::Counter, 12), (43, ProfileKind::Jump, 13)]);
        assert_eq!(data.cells.len(), 14);
        assert!(data.at(0).is_none());
    }

    #[test]
    fn test_count_case() {
        // 0: iload_0, 1: tableswitch 5..=6; and with a lookupswitch of -3 and 9
        for (op, words, keys) in [(0xaa, vec![27i32, 5, 6, 27, 27], [5, 6, 7]), (0xab, vec![35, 2, -3, 35, 9, 35], [-3, 9, 5])] {
            let mut code = vec![0x1a, op, 0, 0];
            for word in &words { code.extend(word.to_be_bytes()); }
            code.push(0xb1);
            let data = MethodData::new(&code);
            let switch = BytecodeStream::new(&code).find(|b| b.bci == 1).unwrap();
            for (i, key) in keys.into_iter().enumerate() { for _ in 0..=i { data.count_case(&switch, key); } }
            data.count_case(&switch, i32::MIN);
            let profile = data.at(1).unwrap();
            assert_eq!((profile.case_count(0), profile.case_count(1), profile.count()), (1, 2, 4));
        }
    }

    #[test]
    fn test_counts_and_traps() {
        // 0: iload_0, 1: ifeq 4, 4: return
        let data = MethodData::new(&[0x1a, 0x99, 0, 3, 0xb1]);
        let branch = data.at(1).unwrap();
        // As compiled code does.
        unsafe { *(branch.address(1) as *mut u64) += 5; }
        assert_eq!((branch.taken(), branch.not_taken()), (0, 5));
        use TrapReason::{NullCheck, RangeCheck};
        let often: Vec<bool> = (0..4).map(|_| data.record_trap(1, NullCheck).0).collect();
        assert_eq!(often, [false, false, false, true]);
        assert!(!data.record_trap(4, RangeCheck).0);
        assert!(data.has_trap(1, NullCheck) && !data.has_trap(1, RangeCheck) && data.has_trap(4, RangeCheck) && !data.has_trap(0, RangeCheck));
        assert!(!data.has_too_many_traps(4, NullCheck));
    }
}
