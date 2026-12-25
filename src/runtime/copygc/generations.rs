//! The generational heap, laid out and sized as HotSpot's Serial collector
//! (gc/serial: DefNewGeneration, TenuredGeneration): eden and two survivor
//! spaces form the young generation, the old generation is one contiguous
//! space with a block offset table. Every space is a bump pointer over a
//! reserved address range, committed as it grows.
//!
//! Eden grows, too, while collections take more of the time than they should
//! (PSAdaptiveSizePolicy::adjust_eden_for_throughput), until the next full collection.
//!
//! The survivor spaces grow as the Parallel collector's do when more survives than
//! fits (PSAdaptiveSizePolicy). Serial's have a fixed size: it promotes the rest, most of
//! it garbage soon after, which fills the old generation up to a full collection.
//!
//! Two more differences from Serial, both because natives allocate where no collection
//! can run (they hold bare oops):
//!  - eden's capacity is a trigger, not a wall: reaching it arms the safepoint
//!    poll, and allocation continues until the next poll. Eden sits last in the
//!    young reservation so that it has room to do so;
//!  - the old generation may likewise pass its maximum during a young
//!    collection; the next collection is then a full one. A promotion therefore
//!    never fails, and there is no promotion-failure path.

use crate::os_memory::{self, Access};
use crate::runtime::compressed_oops::NarrowOop;
use crate::class_loader::class_file::ReferenceFields;
use crate::runtime::arena::{commit_accounting, page_bytes, reservation_bytes, AllocToken, INSTANCE_HEADER_SLOTS};
use crate::runtime::cardtable::{self, CARD_BYTES, CARD_SHIFT};
use crate::runtime::types::{ElemType, KlassPtr, Oop, Slot};
use std::time::Instant;

const SLOT: usize = std::mem::size_of::<Slot>();
/// Commit step of a space.
const COMMIT_GRANULE: usize = 2 * 1024 * 1024;
/// Generation::GenGrain.
const GEN_GRAIN: usize = 64 * 1024;
/// -XX:NewRatio, SurvivorRatio, TargetSurvivorRatio, MaxTenuringThreshold,
/// MinHeapFreeRatio, MaxHeapFreeRatio, MinHeapDeltaBytes (ScaleForWordSize(128K)).
const NEW_RATIO: usize = 2;
const SURVIVOR_RATIO: usize = 8;
const TARGET_SURVIVOR_RATIO: usize = 50;
/// The largest part of the young generation that one survivor space takes (-XX:MinSurvivorRatio),
/// and after how many collections it can grow (-XX:AdaptiveSizePolicyReadyThreshold).
const MIN_SURVIVOR_RATIO: usize = 3;
const READY_THRESHOLD: u32 = 5;
fn max_tenuring_threshold() -> u32 { crate::runtime::arguments::flags().MaxTenuringThreshold }
/// -XX:GCTimeRatio as of G1, which HotSpot takes by default: the time of the program for each that
/// collections take. YoungGenerationSizeIncrement and AdaptiveTimeWeight, in percent.
const GC_TIME_RATIO: f64 = 12.0;
const YOUNG_SIZE_INCREMENT: usize = 20;
const TIME_WEIGHT: u32 = 25;
const MIN_HEAP_FREE_RATIO: usize = 40;
const MAX_HEAP_FREE_RATIO: usize = 70;
const MIN_HEAP_DELTA_BYTES: usize = 128 * 1024 * 13 / 10;
/// AgeTable::table_size (markWord::max_age + 1).
pub const AGE_TABLE_SIZE: usize = Oop::MAX_AGE as usize + 1;

fn align_up(n: usize, a: usize) -> usize { (n + a - 1) & !(a - 1) }
fn align_down(n: usize, a: usize) -> usize { n & !(a - 1) }

/// Size in slots (header included) of the object at `addr`.
/// SAFETY: `addr` is the address of a live, unforwarded object.
#[inline(always)]
pub unsafe fn object_slots(addr: usize) -> usize {
    unsafe {
        let oop = &*(addr as *const Oop);
        match oop.klass.get() {
            Some(cf) if cf.is_array_klass =>
                cf.array_elem.array_slots(oop.len as usize),
            Some(cf) => cf.instance_slots(),
            None => panic!("object {addr:#x} without a klass"),
        }
    }
}

/// The location of a reference in the heap (HotSpot's `narrowOop*`).
#[derive(Clone, Copy)]
pub struct RefSlot(*mut NarrowOop);

impl RefSlot {
    pub fn at(p: *mut NarrowOop) -> Self { RefSlot(p) }
    #[inline(always)]
    pub fn addr(self) -> usize { self.0 as usize }
    /// SAFETY: the slot is in a live object.
    #[inline(always)]
    pub unsafe fn load(self) -> usize { unsafe { (*self.0).as_ref() as usize } }
    /// SAFETY: as `load`.
    #[inline(always)]
    pub unsafe fn store(self, v: usize) { unsafe { *self.0 = NarrowOop::encode(v as u64); } }
}

/// What the collector knows of the class of a java.lang.ref.Reference.
/// SAFETY: as `object_slots`.
#[inline(always)]
pub unsafe fn reference_fields<'a>(addr: usize) -> Option<&'a ReferenceFields> {
    // SAFETY: see above. Classes and their layouts stay as long as the VM.
    unsafe {
        let klass = (*(addr as *const Oop)).klass.get()?;
        klass.field_layout_if_built()?.reference.as_ref()
    }
}

/// Call `f` with each reference slot of the object at `addr` that lies in
/// `[lo, hi)`.
/// SAFETY: as `object_slots`.
#[inline(always)]
pub unsafe fn for_each_ref_slot(addr: usize, lo: usize, hi: usize, mut f: impl FnMut(RefSlot)) {
    unsafe {
        let oop = &*(addr as *const Oop);
        let Some(cf) = oop.klass.get() else { return };
        if cf.is_array_klass {
            if !cf.array_element_is_ref { return; }
            let base = addr + ElemType::Ref.base_offset();
            let mut p = base.max(lo);
            let end = (base + oop.len as usize * std::mem::size_of::<NarrowOop>()).min(hi);
            while p < end {
                f(RefSlot(p as *mut NarrowOop));
                p += std::mem::size_of::<NarrowOop>();
            }
        } else {
            for &offset in cf.field_layout().oop_offsets.iter() {
                let p = addr + offset as usize;
                if p >= lo && p < hi { f(RefSlot(p as *mut NarrowOop)); }
            }
        }
    }
}

/// A reserved address range (HotSpot ReservedSpace), unmapped on drop.
struct Reservation { base: usize, len: usize }

impl Reservation {
    /// Address space for objects, where compressed references can point.
    fn heap(len: usize) -> Self {
        let len = align_up(len, page_bytes());
        Reservation { base: crate::runtime::compressed_oops::reserve_heap(len, Access::None), len }
    }
    fn new(len: usize, access: Access) -> Self {
        let len = align_up(len, page_bytes());
        let base = os_memory::reserve(0, len, access)
            .unwrap_or_else(|| panic!("cannot reserve {len} bytes of heap: {}", std::io::Error::last_os_error()));
        Reservation { base, len }
    }
    fn end(&self) -> usize { self.base + self.len }
}

impl Drop for Reservation {
    fn drop(&mut self) { unsafe { os_memory::release(self.base, self.len); } }
}

/// HotSpot ContiguousSpace over a VirtualSpace. All fields are byte addresses.
pub struct ContiguousSpace { bottom: usize, top: usize, committed: usize, end: usize }

impl ContiguousSpace {
    fn new(bottom: usize, end: usize) -> Self { Self { bottom, top: bottom, committed: bottom, end } }

    #[inline(always)]
    pub fn bottom(&self) -> usize { self.bottom }
    #[inline(always)]
    pub fn top(&self) -> usize { self.top }
    #[inline(always)]
    pub fn used(&self) -> usize { self.top - self.bottom }
    #[inline(always)]
    pub fn contains(&self, addr: usize) -> bool { addr >= self.bottom && addr < self.top }

    /// Bump-allocate `bytes`; the memory is not cleared. There is always some behind the last
    /// object, which can be of 8 bytes: `Oop::len` is after those.
    #[inline(always)]
    pub fn allocate(&mut self, bytes: usize) -> usize {
        let p = self.top;
        let top = p + bytes;
        if top >= self.committed { self.commit_to(top + 1); }
        self.top = top;
        p
    }

    /// Bump-allocate `bytes` if they fit below `limit`.
    #[inline(always)]
    pub fn allocate_below(&mut self, bytes: usize, limit: usize) -> Option<usize> {
        if self.top + bytes > limit { return None; }
        Some(self.allocate(bytes))
    }

    #[cold]
    fn commit_to(&mut self, top: usize) {
        assert!(top <= self.end, "heap address space exhausted: need {} bytes, reserved {}",
            top - self.bottom, self.end - self.bottom);
        let to = align_up(top, COMMIT_GRANULE).min(self.end);
        // SAFETY: in the reservation of this space.
        let is_done = unsafe { os_memory::commit(self.committed, to - self.committed) };
        assert!(is_done, "cannot commit heap memory: {}", std::io::Error::last_os_error());
        commit_accounting((to - self.committed) as isize);
        self.committed = to;
    }

    /// Return the memory above `limit` to the OS.
    fn uncommit_above(&mut self, limit: usize) {
        let from = align_up(limit.max(self.top + 1), COMMIT_GRANULE);
        if from >= self.committed { return; }
        let len = self.committed - from;
        // SAFETY: in the reservation of this space, and above its last object.
        let is_done = unsafe { os_memory::uncommit(from, len) };
        assert!(is_done, "cannot uncommit heap memory: {}", std::io::Error::last_os_error());
        commit_accounting(-(len as isize));
        self.committed = from;
    }

    /// Empty the space. With -XX:+ZapUnusedHeapArea its old contents are
    /// overwritten (HotSpot SpaceDecorator::Mangle), so that a stale reference
    /// into it is recognizable.
    fn clear(&mut self, mangle: bool) {
        if mangle {
            let words = unsafe { std::slice::from_raw_parts_mut(self.bottom as *mut u64, self.used() / SLOT) };
            words.fill(crate::runtime::heap::COPYGC_POISON_SENTINEL);
        }
        self.top = self.bottom;
    }

    /// Walk the objects. In eden all TLABs must have been retired.
    pub fn for_each_object(&self, mut f: impl FnMut(usize)) {
        let mut p = self.bottom;
        while p < self.top {
            let size = unsafe { object_slots(p) };
            f(p);
            p += size * SLOT;
        }
    }
}

impl Drop for ContiguousSpace {
    fn drop(&mut self) { commit_accounting(-((self.committed - self.bottom) as isize)); }
}

/// TenuredGeneration: a contiguous space plus the block offset table, which
/// gives for each card the start of the object covering the card's first word
/// (SerialBlockOffsetTable).
pub struct OldGen {
    space: ContiguousSpace,
    /// Per card of the reservation: slots from the covering object's start to
    /// the card's start.
    offsets: Reservation,
    capacity: usize,
    _reservation: Reservation,
}

impl OldGen {
    fn new(capacity: usize) -> Self {
        let reservation = Reservation::heap(reservation_bytes());
        let offsets = Reservation::new((reservation.len >> CARD_SHIFT) * std::mem::size_of::<u32>(),
            Access::ReadWrite);
        OldGen { space: ContiguousSpace::new(reservation.base, reservation.end()), offsets, capacity, _reservation: reservation }
    }

    pub fn space(&self) -> &ContiguousSpace { &self.space }

    #[inline(always)]
    fn offset_entry(&self, card: usize) -> *mut u32 {
        (self.offsets.base as *mut u32).wrapping_add(card - (self.space.bottom >> CARD_SHIFT))
    }

    /// Allocate an object, expanding the generation when it is full
    /// (TenuredGeneration::allocate, expand_and_allocate).
    #[inline]
    pub fn allocate(&mut self, slots: usize) -> usize {
        let start = self.space.allocate(slots * SLOT);
        // SerialBlockOffsetTable::update_for_block.
        let end = self.space.top;
        let mut card = (start + CARD_BYTES - 1) >> CARD_SHIFT;
        while (card << CARD_SHIFT) < end {
            unsafe { *self.offset_entry(card) = (((card << CARD_SHIFT) - start) / SLOT) as u32; }
            card += 1;
        }
        let used = self.space.used();
        if used > self.capacity {
            self.capacity += align_up((used - self.capacity).max(MIN_HEAP_DELTA_BYTES), GEN_GRAIN);
        }
        start
    }

    /// Start of the object covering the first word of `card`.
    #[inline]
    pub fn block_start(&self, card: usize) -> usize {
        (card << CARD_SHIFT) - unsafe { *self.offset_entry(card) } as usize * SLOT
    }
}

/// AdaptivePaddedAverage (gc/shared/gcUtil.hpp) with AdaptiveSizePolicyWeight = 10, and
/// SurvivorPadding and PromotedPadding = 3.
#[derive(Default)]
struct PaddedAverage { average: f64, deviation: f64, samples: u32, old: bool }

impl PaddedAverage {
    const WEIGHT: u32 = 10;
    const PADDING: f64 = 3.0;
    const OLD_THRESHOLD: u32 = 100;

    fn exp_avg(avg: f64, sample: f64, weight: u32) -> f64 {
        (100.0 - weight as f64) * avg / 100.0 + weight as f64 * sample / 100.0
    }
    /// AdaptivePaddedNoZeroDevAverage::sample
    fn sample_no_zero_deviation(&mut self, v: f64) {
        let deviation = self.deviation;
        self.sample(v);
        if v == 0.0 { self.deviation = deviation; }
    }
    fn sample(&mut self, v: f64) {
        self.samples += 1;
        if !self.old && self.samples > Self::OLD_THRESHOLD { self.old = true; }
        let count_weight = if self.old { 0 } else { Self::OLD_THRESHOLD / self.samples };
        let weight = Self::WEIGHT.max(count_weight);
        self.average = Self::exp_avg(self.average, v, weight);
        self.deviation = Self::exp_avg(self.deviation, (v - self.average).abs(), weight);
    }
    fn padded(&self) -> usize { (self.average + Self::PADDING * self.deviation) as usize }
}

pub struct GenHeap {
    eden: ContiguousSpace,
    from: ContiguousSpace,
    to: ContiguousSpace,
    old: OldGen,
    /// The heap maximum the capacities below were derived from.
    max: usize,
    /// DefNewGeneration's initial (minimum) and maximum size, and
    /// TenuredGeneration's initial and maximum size.
    new_size: usize,
    max_new_size: usize,
    old_size: usize,
    max_old_size: usize,
    eden_capacity: usize,
    survivor_capacity: usize,
    young_capacity: usize,
    /// What the young generation has grown to for the time that collections took.
    young_for_throughput: usize,
    /// The part of the time that collections take, on average (AdaptiveSizePolicy::gc_cost).
    gc_cost: f64,
    end_of_last_collection: Instant,
    tenuring_threshold: u32,
    avg_promoted: PaddedAverage,
    /// What survived, or would have if it had fit.
    avg_survived: PaddedAverage,
    old_used_at_prologue: usize,
    old_capacity_at_prologue: usize,
    shrink_factor: usize,
    mangle: bool,
    /// See `attach_poll`.
    poll: *const crate::runtime::safepoint::SafepointPoll,
    gc_state: *const crate::runtime::gc::GcState,
    young_reservation: Reservation,
}

// SAFETY: allocation and collection mutate the spaces only under alloc_lock
// (witnessed by AllocToken) or with the world stopped; other threads only read
// the bump pointers.
unsafe impl Send for GenHeap {}
unsafe impl Sync for GenHeap {}

impl GenHeap {
    pub fn new() -> Self {
        cardtable::init();
        let max = crate::runtime::gc::gc_threshold();
        let young_max = young_sizes(max).1;
        // Eden needs far less than the reservation of a heap, so the largest survivor spaces
        // are a part of it.
        let survivor_max = align_up(young_max / MIN_SURVIVOR_RATIO, COMMIT_GRANULE);
        // Threads fill it further until they reach the safepoint. Addresses are free, but for WebAssembly, which has 4 GB of them.
        let eden_max = if cfg!(target_family = "wasm") { align_up(young_max, COMMIT_GRANULE) + (256 << 20) } else { reservation_bytes() };
        let young = Reservation::heap(2 * align_up(young_max / (SURVIVOR_RATIO + 2), COMMIT_GRANULE) + eden_max);
        let s1 = young.base + survivor_max;
        let eden = s1 + survivor_max;
        let mut h = GenHeap {
            eden: ContiguousSpace::new(eden, young.end()),
            from: ContiguousSpace::new(young.base, s1),
            to: ContiguousSpace::new(s1, eden),
            old: OldGen::new(0),
            max: 0,
            new_size: 0, max_new_size: 0, old_size: 0, max_old_size: 0,
            eden_capacity: 0, survivor_capacity: 0, young_capacity: 0,
            young_for_throughput: 0, gc_cost: 0.0, end_of_last_collection: Instant::now(),
            tenuring_threshold: max_tenuring_threshold(),
            avg_promoted: PaddedAverage::default(),
            avg_survived: PaddedAverage::default(),
            old_used_at_prologue: 0,
            old_capacity_at_prologue: 0,
            shrink_factor: 0,
            mangle: crate::runtime::arguments::flags().ZapUnusedHeapArea,
            poll: std::ptr::null(),
            gc_state: std::ptr::null(),
            young_reservation: young,
        };
        h.set_max(max);
        h
    }

    pub fn set_max(&mut self, max: usize) {
        if max == self.max { return; }
        self.max = max;
        let initial = crate::runtime::gc::initial_heap_size(max);
        (self.new_size, self.max_new_size) = young_sizes(max);
        self.old_size = initial.saturating_sub(self.new_size);
        self.max_old_size = max.saturating_sub(self.max_new_size);
        self.old.capacity = self.old_size.max(self.old.space.used());
        self.set_young_capacity(self.new_size);
    }

    /// DefNewGeneration::compute_space_boundaries, with the survivor spaces as large as
    /// PSAdaptiveSizePolicy::compute_survivor_space_size_and_threshold wants them, if that is more.
    fn set_young_capacity(&mut self, capacity: usize) {
        self.young_capacity = capacity;
        let survivor_part = |ratio: usize| align_down(capacity / ratio, GEN_GRAIN).max(GEN_GRAIN);
        let wanted = if self.avg_survived.samples < READY_THRESHOLD { 0 } else { align_up(self.avg_survived.padded(), GEN_GRAIN) };
        self.survivor_capacity = wanted.min(survivor_part(MIN_SURVIVOR_RATIO))
            .max(survivor_part(SURVIVOR_RATIO + 2))
            .min(self.to.end - self.to.bottom - GEN_GRAIN)
            .min(self.from.end - self.from.bottom - GEN_GRAIN);
        // From-space can hold more than the next survivors are to take.
        self.eden_capacity = capacity - self.survivor_capacity - self.survivor_capacity.max(self.from.used());
    }

    pub fn eden_capacity(&self) -> usize { self.eden_capacity }

    /// Connect allocation to the VM's safepoint polls: when eden fills,
    /// the next safepoint poll collects.
    pub(crate) fn attach_poll(&mut self, poll: *const crate::runtime::safepoint::SafepointPoll,
                              gc_state: *const crate::runtime::gc::GcState) {
        self.poll = poll;
        self.gc_state = gc_state;
    }

    #[inline(always)]
    fn note_growth(&self) {
        if self.poll.is_null() { return; }
        let gc = unsafe { &*self.gc_state };
        if gc.stress || self.eden.used() >= gc.threshold {
            unsafe { &*self.poll }.arm(crate::runtime::safepoint::POLL_GC_NEEDED);
        }
    }

    /// Allocate a zeroed object of `size` slots. One that eden could
    /// not hold even when empty goes to the old generation
    /// (DefNewGeneration::should_allocate, SerialHeap::mem_allocate_work).
    pub fn alloc(&mut self, _token: &AllocToken<'_>, klass: KlassPtr, size: usize) -> *mut Oop {
        let bytes = size * SLOT;
        let too_large = !self.gc_state.is_null() && bytes > unsafe { &*self.gc_state }.threshold;
        let p = if too_large { self.old.allocate(size) } else { self.eden.allocate(bytes) };
        unsafe {
            Oop::init_header(p as *mut Oop, klass);
            std::ptr::write_bytes((p as *mut Slot).add(INSTANCE_HEADER_SLOTS), 0, size - INSTANCE_HEADER_SLOTS);
        }
        self.note_growth();
        p as *mut Oop
    }

    /// Reserve a TLAB of `n` slots in eden. Its memory is not cleared.
    pub fn reserve_slab(&mut self, _token: &AllocToken<'_>, n: usize) -> *mut Slot {
        let p = self.eden.allocate(n * SLOT);
        self.note_growth();
        p as *mut Slot
    }

    #[inline(always)]
    pub fn eden_used(&self) -> usize { self.eden.used() }
    #[inline(always)]
    pub fn used_bytes(&self) -> usize { self.eden.used() + self.from.used() + self.old.space.used() }
    /// SerialHeap::initialize_serial: the pools for java.lang.management.
    pub(crate) fn pool_usage(&self) -> [[usize; 4]; 3] {
        let survivor = |young: usize| align_down(young / (SURVIVOR_RATIO + 2), GEN_GRAIN).max(GEN_GRAIN);
        let eden = |young: usize| young - 2 * survivor(young);
        [
            [eden(self.new_size), self.eden.used(), self.eden_capacity.max(self.eden.used()), eden(self.max_new_size)],
            [survivor(self.new_size), self.from.used(), self.survivor_capacity.max(self.from.used()), survivor(self.max_new_size)],
            [self.old_size, self.old.space.used(), self.old.capacity.max(self.old.space.used()), self.max_old_size],
        ]
    }

    /// SerialHeap::object_iterate: also the dead ones. The world is stopped, and all TLABs are retired.
    pub(crate) fn object_iterate(&self, mut f: impl FnMut(usize)) {
        for space in [&self.eden, &self.from, &self.old.space] { space.for_each_object(&mut f); }
    }

    /// SerialHeap::capacity: eden, one survivor space and the old generation.
    pub fn capacity_bytes(&self) -> usize {
        (self.eden_capacity + self.survivor_capacity + self.old.capacity).max(self.used_bytes())
    }

    #[inline(always)]
    pub fn is_in_young(&self, addr: usize) -> bool {
        addr.wrapping_sub(self.young_reservation.base) < self.young_reservation.len
    }
    /// True for an address in the used part of the heap.
    #[inline]
    pub fn contains(&self, addr: usize) -> bool {
        self.eden.contains(addr) || self.from.contains(addr) || self.old.space.contains(addr)
    }
    /// The used address ranges, in address order.
    pub fn used_ranges(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<_> = [&self.eden, &self.from, &self.old.space].iter()
            .map(|s| (s.bottom, s.top)).filter(|(lo, hi)| lo < hi).collect();
        v.sort_unstable();
        v
    }
    /// A slot-aligned address in the used heap whose klass word is set.
    pub fn is_valid_oop(&self, candidate: u64) -> bool {
        let p = candidate as usize;
        p.is_multiple_of(SLOT) && self.contains(p) && !unsafe { &*(p as *const Oop) }.klass.is_null()
    }

    // ─── Collection ─────────────────────────────────────────────────────────

    /// SerialHeap::is_young_gc_safe: whether the old generation has room for
    /// what a young collection is expected to promote.
    pub fn young_collection_is_safe(&self) -> bool {
        let available = self.max_old_size.saturating_sub(self.old.space.used());
        available >= self.avg_promoted.padded() || available >= self.eden.used() + self.from.used()
    }

    /// Generation::gc_prologue.
    pub fn prologue(&mut self) {
        self.old_used_at_prologue = self.old.space.used();
        self.old_capacity_at_prologue = self.old.capacity;
    }

    pub(super) fn young_collection_parts(&mut self) -> super::scavenge::YoungParts<'_> {
        super::scavenge::YoungParts {
            young: (self.young_reservation.base, self.young_reservation.len),
            eden: (self.eden.bottom, self.eden.top),
            from: (self.from.bottom, self.from.top),
            to_limit: self.to.bottom + self.survivor_capacity,
            to: &mut self.to,
            old: &mut self.old,
            tenuring_threshold: self.tenuring_threshold,
        }
    }

    /// The end of DefNewGeneration::collect: empty eden and from-space, swap the
    /// survivor spaces and choose the next tenuring threshold; then
    /// TenuredGeneration::update_gc_stats and DefNewGeneration::compute_new_size.
    pub fn finish_young_collection(&mut self, survivors: &super::scavenge::Survivors) {
        self.eden.clear(self.mangle);
        self.from.clear(self.mangle);
        std::mem::swap(&mut self.from, &mut self.to);
        self.tenuring_threshold = compute_tenuring_threshold(&survivors.ages,
            self.survivor_capacity / SLOT * TARGET_SURVIVOR_RATIO / 100);
        let promoted = self.old.space.used() - self.old_used_at_prologue;
        self.avg_promoted.sample_no_zero_deviation(promoted as f64);
        // PSAdaptiveSizePolicy::update_averages
        let survived = self.from.used() + if survivors.have_overflowed { promoted } else { 0 };
        self.avg_survived.sample(survived as f64);
        if self.avg_survived.samples >= READY_THRESHOLD && self.gc_cost > 1.0 / (1.0 + GC_TIME_RATIO) {
            let grown = align_up(self.young_capacity / 100 * (100 + YOUNG_SIZE_INCREMENT), GEN_GRAIN);
            self.young_for_throughput = grown.min(self.max_new_size);
        }
        self.compute_new_young_size();
    }

    /// AdaptiveSizePolicy::minor_collection_end: a collection that began then has ended.
    pub fn sample_cost(&mut self, begin: Instant) {
        let (end, since) = (Instant::now(), self.end_of_last_collection);
        let cost = (end - begin).as_secs_f64() / (end - since).as_secs_f64();
        self.gc_cost = PaddedAverage::exp_avg(self.gc_cost, cost, TIME_WEIGHT);
        self.end_of_last_collection = end;
    }

    /// Where the young generation's addresses begin.
    pub(super) fn young_start(&self) -> usize { self.young_reservation.base }
    /// The used parts of the old generation, from-space and eden.
    pub(super) fn spaces(&self) -> [(usize, usize); 3] { [&self.old.space, &self.from, &self.eden].map(|s| (s.bottom, s.top)) }

    /// The end of a full collection: move everything alive to the old generation, where
    /// `compaction` has planned. The young generation is empty then.
    /// SAFETY: the roots are updated, and the world is still stopped.
    pub unsafe fn compact(&mut self, compaction: &super::compact::Compaction) {
        let old = &mut self.old;
        let end = old.space.top;
        old.space.top = old.space.bottom;
        // SAFETY: see above.
        unsafe { compaction.move_objects(|slots| old.allocate(slots)); }
        let (bottom, top) = (old.space.bottom, old.space.top);
        if self.mangle && top < end {
            // SAFETY: it was in use, and holds nothing alive.
            unsafe { std::slice::from_raw_parts_mut(top as *mut u64, (end - top) / SLOT) }.fill(crate::runtime::heap::COPYGC_POISON_SENTINEL);
        }
        // No old-to-young reference is left.
        if end.max(top) > bottom {
            let n = ((end.max(top) - 1) >> CARD_SHIFT) - (bottom >> CARD_SHIFT) + 1;
            // SAFETY: the cards of the old generation.
            unsafe { std::ptr::write_bytes(cardtable::byte_for(bottom), cardtable::CLEAN, n); }
        }
        self.eden.clear(self.mangle);
        self.from.clear(self.mangle);
        self.compute_new_old_size();
        self.young_for_throughput = 0;
        self.old.space.uncommit_above(bottom + self.old.capacity);
        self.compute_new_young_size();
    }

    /// DefNewGeneration::compute_new_size.
    fn compute_new_young_size(&mut self) {
        let capacity = if self.from.used() == 0 && self.to.used() == 0 {
            align_up(self.old.capacity / NEW_RATIO, GEN_GRAIN).clamp(self.new_size, self.max_new_size.max(self.new_size))
        } else {
            self.young_capacity
        };
        self.set_young_capacity(capacity.max(self.young_for_throughput));
        // Give back what a burst past eden's capacity (or a shrink) left behind.
        let (eden, survivor) = (self.eden_capacity, self.survivor_capacity);
        for (space, capacity) in [(&mut self.eden, eden), (&mut self.from, survivor), (&mut self.to, survivor)] {
            space.uncommit_above(space.bottom + capacity + 4 * COMMIT_GRANULE);
        }
    }

    /// TenuredGeneration::compute_new_size_inner.
    fn compute_new_old_size(&mut self) {
        let current_shrink_factor = std::mem::replace(&mut self.shrink_factor, 0);
        let used = self.old.space.used();
        let capacity = self.old.capacity;
        let min_desired = (used / (100 - MIN_HEAP_FREE_RATIO) * 100).max(self.old_size);
        if capacity < min_desired {
            let expand = min_desired - capacity;
            if expand >= MIN_HEAP_DELTA_BYTES {
                self.old.capacity = (capacity + align_up(expand, GEN_GRAIN)).min(self.max_old_size.max(capacity));
            }
            return;
        }
        let max_shrink = capacity - min_desired;
        let max_desired = (used / (100 - MAX_HEAP_FREE_RATIO) * 100).max(self.old_size);
        let mut shrink = 0;
        if capacity > max_desired {
            shrink = (capacity - max_desired) / 100 * current_shrink_factor;
            self.shrink_factor = if current_shrink_factor == 0 { 10 } else { (current_shrink_factor * 4).min(100) };
        }
        if capacity > self.old_capacity_at_prologue {
            shrink = shrink.max((capacity - self.old_capacity_at_prologue).min(max_shrink));
        }
        if shrink >= MIN_HEAP_DELTA_BYTES { self.old.capacity = capacity - align_down(shrink, GEN_GRAIN); }
    }

    // ─── Verification (-XX:+VerifyAfterGC) ──────────────────────

    /// CardTableRS::verify: every old-to-young reference lies on a dirty card.
    /// One on a clean card is a store that skipped the barrier.
    pub fn verify_remembered_set(&self) {
        self.old.space.for_each_object(|obj| unsafe {
            for_each_ref_slot(obj, 0, usize::MAX, |p| {
                let v = p.load();
                if v != 0 && self.is_in_young(v) && *cardtable::byte_for(p.addr()) == cardtable::CLEAN {
                    panic!("[COPYGC_VERIFY] old object {:#x} ({}) offset {} -> young {:#x} on a clean card: \
                        a reference store without its card mark", obj, klass_name(obj),
                        p.addr() - obj, v);
                }
            });
        });
    }

    /// Universe::verify after a collection: every reference in the survivors
    /// and the old generation points at an object of a known klass.
    pub fn verify_heap(&self, valid_klass: impl Fn(usize) -> bool) {
        for space in [&self.from, &self.old.space] {
            space.for_each_object(|obj| unsafe {
                for_each_ref_slot(obj, 0, usize::MAX, |p| {
                    let v = p.load();
                    if v == 0 { return; }
                    if v % SLOT != 0 || !self.contains(v) || !valid_klass((*(v as *const Oop)).klass.address()) {
                        panic!("[COPYGC_VERIFY] object {:#x} ({}) offset {} -> {:#x}, not an object after the collection",
                            obj, klass_name(obj), p.addr() - obj, v);
                    }
                });
            });
        }
    }
}

/// SAFETY: as `object_slots`.
unsafe fn klass_name(obj: usize) -> String {
    unsafe { (*(obj as *const Oop)).klass.get().map(|c| c.get_name().to_string()).unwrap_or_else(|| "?".into()) }
}

/// GenArguments::initialize_size_info: the size of the young generation at first and at most, by
/// NewRatio unless it is given.
fn young_sizes(max: usize) -> (usize, usize) {
    let initial = crate::runtime::gc::initial_heap_size(max);
    let flags = crate::runtime::arguments::flags();
    // There is room for an old generation.
    let bounded = |size: usize, heap: usize| align_down(size.min(heap.saturating_sub(GEN_GRAIN)), GEN_GRAIN).max(3 * GEN_GRAIN);
    let scale = |heap: usize| bounded(heap / (NEW_RATIO + 1), heap);
    let given = flags.NewSize.map(|size| bounded(size, initial));
    let max_young = flags.MaxNewSize.map_or_else(|| scale(max), |size| bounded(size, max)).max(given.unwrap_or(0));
    if max == initial {
        let size = given.unwrap_or(max_young);
        return (size, size);
    }
    (given.unwrap_or_else(|| scale(initial).min(max_young)), max_young)
}

/// AgeTable::compute_tenuring_threshold.
fn compute_tenuring_threshold(ages: &[usize; AGE_TABLE_SIZE], desired_survivor_slots: usize) -> u32 {
    let mut total = 0;
    let mut age = 1;
    while age < AGE_TABLE_SIZE {
        total += ages[age];
        if total > desired_survivor_slots { break; }
        age += 1;
    }
    (age as u32).min(max_tenuring_threshold())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tenuring_threshold() {
        let mut ages = [0usize; AGE_TABLE_SIZE];
        assert_eq!(compute_tenuring_threshold(&ages, 100), max_tenuring_threshold());
        ages[1] = 60;
        ages[2] = 60;
        assert_eq!(compute_tenuring_threshold(&ages, 100), 2);
        ages[1] = 101;
        assert_eq!(compute_tenuring_threshold(&ages, 100), 1);
    }

    #[test]
    fn test_survivor_spaces_fit_what_survives() {
        const M: usize = 1 << 20;
        let mut heap = GenHeap::new();
        heap.set_young_capacity(30 * M);
        let sizes = |h: &GenHeap| (h.eden_capacity / M, h.survivor_capacity / M);
        assert_eq!(sizes(&heap), (24, 3));
        let mut survive = |bytes: usize| {
            heap.avg_survived = PaddedAverage::default();
            for _ in 0..READY_THRESHOLD { heap.avg_survived.sample(bytes as f64); }
            heap.set_young_capacity(30 * M);
            sizes(&heap)
        };
        // As in Serial, more if that is too little, and at most a third.
        assert_eq!(survive(M), (24, 3));
        assert_eq!(survive(5 * M), (20, 5));
        assert_eq!(survive(50 * M), (10, 10));
        assert_eq!(survive(M), (24, 3));
    }

    #[test]
    fn test_eden_grows_while_collections_take_too_long() {
        let mut heap = GenHeap::new();
        let mut collect = |cost: f64| {
            heap.gc_cost = cost;
            heap.prologue();
            heap.finish_young_collection(&crate::runtime::copygc::scavenge::Survivors { ages: [0; AGE_TABLE_SIZE], have_overflowed: false });
            heap.young_capacity
        };
        // A thirteenth of the time is fine, and the first collections don't count.
        let initial = collect(0.5);
        for _ in 2..READY_THRESHOLD { assert_eq!(collect(0.5), initial); }
        assert_eq!(collect(0.07), initial);
        let grown = collect(0.08);
        assert!(grown > initial);
        assert_eq!(collect(0.07), grown);
        for _ in 0..100 { collect(0.5); }
        assert_eq!(heap.young_capacity, heap.max_new_size);
    }

    #[test]
    fn test_block_offset_table() {
        cardtable::init();
        let mut old = OldGen::new(0);
        // Small objects, one spanning several cards, small objects again.
        let mut starts = Vec::new();
        for slots in [4usize, 10, 62, 300, 2, 2, 64, 6].iter().cycle().take(200) {
            starts.push((old.allocate(*slots), *slots * SLOT));
        }
        let (lo, hi) = (old.space.bottom >> CARD_SHIFT, (old.space.top - 1) >> CARD_SHIFT);
        for card in lo..=hi {
            let first_word = card << CARD_SHIFT;
            let &(start, _) = starts.iter().find(|(s, n)| *s <= first_word && first_word < s + n).unwrap();
            assert_eq!(old.block_start(card), start);
        }
    }

    #[test]
    fn test_space_commit_and_uncommit() {
        let r = Reservation::new(16 * COMMIT_GRANULE, Access::None);
        let mut s = ContiguousSpace::new(r.base, r.end());
        let p = s.allocate(5 * COMMIT_GRANULE);
        unsafe { *((p + 5 * COMMIT_GRANULE - 8) as *mut u64) = 7; }
        s.clear(false);
        s.uncommit_above(s.bottom + COMMIT_GRANULE);
        assert_eq!(s.committed, s.bottom + COMMIT_GRANULE);
        // Uncommitted memory comes back zeroed.
        let p = s.allocate(5 * COMMIT_GRANULE);
        assert_eq!(unsafe { *((p + 5 * COMMIT_GRANULE - 8) as *const u64) }, 0);
    }
}
