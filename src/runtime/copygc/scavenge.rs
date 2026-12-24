//! The young collection (HotSpot DefNewGeneration::collect): copy what is live
//! in eden and from-space to to-space, or promote it to the old generation when
//! it is old enough or to-space is full. The roots are the VM's roots plus the
//! old-to-young references on dirty cards.

use super::forward::{forwardee, is_forwarded, set_forwarded};
use super::generations::{for_each_ref_slot, object_slots, reference_fields, ContiguousSpace, GenHeap, OldGen, AGE_TABLE_SIZE};
use super::references::{Discovery, Tracer};
use crate::class_loader::class_file::ReferenceFields;
use crate::runtime::cardtable::{self, CARD_SHIFT, CLEAN};
use crate::runtime::types::{Oop, Slot};

const SLOT: usize = std::mem::size_of::<Slot>();

pub struct YoungParts<'a> {
    /// Base and length of the young reservation.
    pub young: (usize, usize),
    /// Used ranges of the spaces being collected.
    pub eden: (usize, usize),
    pub from: (usize, usize),
    pub to: &'a mut ContiguousSpace,
    pub to_limit: usize,
    pub old: &'a mut OldGen,
    pub tenuring_threshold: u32,
}

/// What a young collection found, for `GenHeap::finish_young_collection`.
pub struct Survivors {
    /// Slots surviving in to-space per age (AgeTable::sizes).
    pub ages: [usize; AGE_TABLE_SIZE],
    /// PSScavenge::_survivor_overflow: to-space was too small.
    pub have_overflowed: bool,
}

struct Scavenger<'a, V: Fn(usize) -> bool> {
    p: YoungParts<'a>,
    valid_klass: V,
    survivors: Survivors,
    /// Copied objects whose references are not processed yet.
    pending: Vec<usize>,
    /// None: References are like other objects.
    references: Option<Discovery>,
}

/// Collect the young generation of `heap`. Every slot of `roots` is updated to
/// the new address of its object. `valid_klass` guards the roots as in the full
/// collection (ClassLoader::collect_klass_addrs). Until
/// `GenHeap::finish_young_collection` the collected spaces still hold their forwarding pointers. `pending_references` is the head of that list,
/// one of the roots.
pub fn collect_young(heap: &mut GenHeap, roots: &[*mut u64], valid_klass: impl Fn(usize) -> bool,
                     references: Discovery, pending_references: *mut u64) -> Survivors {
    let p = heap.young_collection_parts();
    let old_top = p.old.space().top();
    let mut s = Scavenger { p, valid_klass, survivors: Survivors { ages: [0; AGE_TABLE_SIZE], have_overflowed: false }, pending: Vec::with_capacity(1024), references: Some(references) };
    for &root in roots {
        unsafe {
            let v = *root;
            let nv = s.forward_root(v as usize) as u64;
            if nv != v { *root = nv; }
        }
    }
    s.scan_old_to_young_refs(old_top);
    s.evacuate_followers();
    if let Some(references) = s.references.take() {
        // SAFETY: a root slot, and what was discovered are the copies of this collection.
        unsafe {
            let mut head = *pending_references as usize;
            references.process(&mut s, &mut head);
            *pending_references = head as u64;
        }
    }
    s.survivors
}

impl<V: Fn(usize) -> bool> Tracer for Scavenger<'_, V> {
    /// DefNewGeneration::IsAliveClosure
    fn is_alive(&self, addr: usize) -> bool { !self.in_young(addr) || self.p.to.contains(addr) || is_forwarded(addr as *const Oop) }
    fn keep_alive(&mut self, addr: usize) -> usize { self.forward(addr) }
    fn evacuate_followers(&mut self) { Scavenger::evacuate_followers(self); }
}

impl<V: Fn(usize) -> bool> Scavenger<'_, V> {
    #[inline(always)]
    fn in_young(&self, addr: usize) -> bool { addr.wrapping_sub(self.p.young.0) < self.p.young.1 }

    #[inline]
    fn forward_root(&mut self, addr: usize) -> usize {
        let within = |(lo, hi): (usize, usize)| addr >= lo && addr < hi;
        if !(within(self.p.eden) || within(self.p.from)) || !addr.is_multiple_of(SLOT) { return addr; }
        let oop = addr as *const Oop;
        let is_object = |at: usize| (self.valid_klass)(unsafe { (*(at as *const Oop)).klass.address() });
        if is_forwarded(oop) {
            let new = forwardee(oop) as usize;
            return if (self.p.to.contains(new) || self.p.old.space().contains(new)) && is_object(new) { new } else { addr };
        }
        if !is_object(addr) { return addr; }
        unsafe { self.copy_to_survivor_space(addr) }
    }

    /// The new address of the object a reference field points at.
    #[inline(always)]
    fn forward(&mut self, addr: usize) -> usize {
        if !self.in_young(addr) || self.p.to.contains(addr) { return addr; }
        let oop = addr as *const Oop;
        if is_forwarded(oop) { return forwardee(oop) as usize; }
        unsafe { self.copy_to_survivor_space(addr) }
    }

    /// DefNewGeneration::copy_to_survivor_space.
    unsafe fn copy_to_survivor_space(&mut self, addr: usize) -> usize {
        unsafe {
            let slots = object_slots(addr);
            let age = (*(addr as *const Oop)).age();
            let survivor = if age < self.p.tenuring_threshold {
                let new = self.p.to.allocate_below(slots * SLOT, self.p.to_limit);
                self.survivors.have_overflowed |= new.is_none();
                new
            } else {
                None
            };
            let new = match survivor {
                Some(new) => {
                    std::ptr::copy_nonoverlapping(addr as *const u64, new as *mut u64, slots);
                    let age = (*(new as *const Oop)).incr_age();
                    self.survivors.ages[age as usize] += slots;
                    new
                }
                None => {
                    let new = self.p.old.allocate(slots);
                    std::ptr::copy_nonoverlapping(addr as *const u64, new as *mut u64, slots);
                    new
                }
            };
            set_forwarded(addr as *mut Oop, new as u64);
            self.pending.push(new);
            new
        }
    }

    /// Process the references of the object at `obj` that lie in `[lo, hi)`
    /// (YoungGenScanClosure; for an old object OldGenScanClosure, which marks
    /// the card of a reference that still points into the young generation).
    #[inline(always)]
    unsafe fn scan(&mut self, obj: usize, lo: usize, hi: usize, tenured: bool) {
        unsafe {
            // An old Reference isn't subject to discovery: it holds its referent.
            let discovered = if tenured { None } else { reference_fields(obj).filter(|fields| self.discover(obj, fields)) };
            for_each_ref_slot(obj, lo, hi, |p| {
                if discovered.is_some_and(|f| [f.referent, f.discovered].contains(&((p.addr() - obj) as u32))) { return; }
                let v = p.load();
                if !self.in_young(v) { return; }
                let nv = self.forward(v);
                p.store(nv);
                if tenured && self.in_young(nv) { cardtable::mark(p.addr() as *const u8); }
            });
        }
    }

    /// SAFETY: as `Discovery::discover`.
    #[inline(never)]
    unsafe fn discover(&mut self, obj: usize, fields: &ReferenceFields) -> bool {
        let Some(mut references) = self.references.take() else { return false };
        // SAFETY: see above.
        let is_discovered = unsafe { references.discover(obj, fields, |referent| self.is_alive(referent)) };
        self.references = Some(references);
        is_discovered
    }

    /// FastEvacuateFollowersClosure.
    fn evacuate_followers(&mut self) {
        while let Some(obj) = self.pending.pop() {
            let tenured = !self.in_young(obj);
            unsafe { self.scan(obj, 0, usize::MAX, tenured); }
        }
    }

    /// CardTableRS::scan_old_to_young_refs / non_clean_card_iterate, over the
    /// old generation as it was before this collection promoted anything.
    /// Every store marks the card of the slot itself, so only the slots on the
    /// dirty cards are looked at.
    fn scan_old_to_young_refs(&mut self, old_top: usize) {
        let bottom = self.p.old.space().bottom();
        if old_top == bottom { return; }
        let end = ((old_top - 1) >> CARD_SHIFT) + 1;
        // The last card may be shared with objects promoted by this collection:
        // it stays dirty.
        let clear_limit = if old_top == end << CARD_SHIFT { end } else { end - 1 };
        let byte = |card: usize| cardtable::byte_for(card << CARD_SHIFT);
        let mut card = bottom >> CARD_SHIFT;
        loop {
            card = find_first_dirty_card(card, end);
            if card == end { return; }
            let first = card;
            while card < end && unsafe { *byte(card) } != CLEAN { card += 1; }
            let clear_end = card.min(clear_limit);
            if first < clear_end {
                unsafe { std::ptr::write_bytes(byte(first), CLEAN, clear_end - first); }
            }
            let (lo, hi) = (first << CARD_SHIFT, (card << CARD_SHIFT).min(old_top));
            let mut obj = self.p.old.block_start(first);
            while obj < hi {
                unsafe {
                    let slots = object_slots(obj);
                    self.scan(obj, lo, hi, true);
                    obj += slots * SLOT;
                }
            }
        }
    }
}

/// CardTableRS::find_first_dirty_card: skips clean cards a word at a time.
fn find_first_dirty_card(mut card: usize, end: usize) -> usize {
    let byte = |card: usize| cardtable::byte_for(card << CARD_SHIFT);
    unsafe {
        while card < end && !(byte(card) as usize).is_multiple_of(8) {
            if *byte(card) != CLEAN { return card; }
            card += 1;
        }
        while card + 8 <= end && *(byte(card) as *const u64) == 0 { card += 8; }
        while card < end && *byte(card) == CLEAN { card += 1; }
    }
    card
}
