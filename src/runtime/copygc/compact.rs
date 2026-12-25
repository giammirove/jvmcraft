//! The full collection: all live objects slide together at the bottom of the old generation,
//! in the order that they have. It is the algorithm of "The Compressor" (Kermany and Petrank,
//! PLDI 2006), stopping the world. HotSpot's Parallel collector and Android's compact with
//! the same kind of tables.
//!
//!  1. Mark: follow the references, and set a bit for each 8 bytes of a live object.
//!  2. Summarize: for each block of 256 bytes, where the first live byte in it goes. This
//!     reads only the bits.
//!  3. Update the roots, then move each object and update its references in one pass.
//!
//! The new address of an object follows from the tables alone, so nothing is written into
//! the old copy, and what is behind an object that has moved can be overwritten. It takes
//! 1/32 of the heap in use, where a copying collection needs room for all that is alive.

use super::generations::{for_each_ref_slot, object_slots, reference_fields, GenHeap};
use super::references::{Discovery, Tracer};
use crate::runtime::types::{Oop, Slot};
use crate::utils::ju4;

const SLOT: usize = std::mem::size_of::<Slot>();
/// An object takes a multiple of that, and begins at one.
const UNIT_SHIFT: u32 = crate::runtime::compressed_oops::LOG_ALIGNMENT;
const UNIT: usize = 1 << UNIT_SHIFT;
/// 32 units, so that their bits and an address in units are one word.
const BLOCK_SHIFT: u32 = UNIT_SHIFT + 5;
const BLOCK: usize = 1 << BLOCK_SHIFT;

/// The live objects in a range of the heap. Of each block: which units are live, in the low
/// half, and the new address of the first one, in units.
struct LiveMap { start: usize, len: usize, blocks: Vec<u64> }

impl LiveMap {
    fn new(start: usize, end: usize) -> Self {
        assert_eq!(start % BLOCK, 0);
        let len = (end - start).next_multiple_of(BLOCK);
        // Zeroed memory from the OS: what covers no object takes no memory.
        LiveMap { start, len, blocks: vec![0; len >> BLOCK_SHIFT] }
    }

    #[inline(always)]
    fn contains(&self, addr: usize) -> bool { addr.wrapping_sub(self.start) < self.len }
    #[inline(always)]
    fn block(&self, addr: usize) -> usize { (addr - self.start) >> BLOCK_SHIFT }
    /// The place of `addr`'s unit in its block.
    #[inline(always)]
    fn unit(addr: usize) -> u32 { (addr >> UNIT_SHIFT) as u32 % u32::BITS }

    #[inline(always)]
    fn is_live(&self, addr: usize) -> bool { self.blocks[self.block(addr)] >> Self::unit(addr) & 1 != 0 }

    /// The object at `addr` is live.
    #[inline]
    fn mark(&mut self, addr: usize, bytes: usize) {
        let end = addr + bytes;
        let (first, last) = (self.block(addr), self.block(end - 1));
        let from = u32::MAX << Self::unit(addr);
        let to = u32::MAX >> (u32::BITS - 1 - Self::unit(end - 1));
        if first == last {
            self.blocks[first] |= (from & to) as u64;
        } else {
            self.blocks[first] |= from as u64;
            self.blocks[first + 1..last].fill(u32::MAX as u64);
            self.blocks[last] |= to as u64;
        }
    }

    /// Decide where the live objects in `[lo, hi)` go: to `to`, one after the other. The end
    /// of the last one.
    fn summarize(&mut self, (lo, hi): (usize, usize), to: usize) -> usize {
        if lo == hi { return to; }
        let mut unit = to >> UNIT_SHIFT;
        let blocks = self.block(lo)..self.block(hi - 1) + 1;
        for block in &mut self.blocks[blocks] {
            let live = *block as u32;
            *block = (unit as u64) << 32 | live as u64;
            unit += live.count_ones() as usize;
        }
        unit << UNIT_SHIFT
    }

    /// Of a live object, after `summarize`.
    #[inline(always)]
    fn new_address(&self, addr: usize) -> usize {
        let block = self.blocks[self.block(addr)];
        let before = block as u32 & ((1 << Self::unit(addr)) - 1);
        ((block >> 32) as usize + before.count_ones() as usize) << UNIT_SHIFT
    }

    /// The first live unit in `[addr, end)`. After a live object that is the next one.
    #[inline(always)]
    fn next_live(&self, addr: usize, end: usize) -> Option<usize> {
        if addr >= end { return None; }
        let mut block = self.block(addr);
        let mut live = self.blocks[block] as u32 & u32::MAX << Self::unit(addr);
        let last = self.block(end - 1);
        while live == 0 {
            if block == last { return None; }
            block += 1;
            live = self.blocks[block] as u32;
        }
        Some(self.start + (block << BLOCK_SHIFT) + ((live.trailing_zeros() as usize) << UNIT_SHIFT))
    }
}

/// Where everything that is alive goes.
pub struct Compaction {
    old: LiveMap,
    young: LiveMap,
    /// The used parts of the old generation, from-space and eden.
    spaces: [(usize, usize); 3],
    /// The head of the pending list. It isn't among the roots if it was empty before.
    pending_references: *mut ju4,
}

impl Compaction {
    /// Find what is alive, and decide where it goes. `valid_klass` guards the roots
    /// (ClassLoader::collect_klass_addrs): a slot can hold something else. `pending_references`
    /// is the head of that list.
    /// SAFETY: the world is stopped, and the roots are valid slots.
    pub unsafe fn plan(heap: &GenHeap, roots: &[*mut ju4], valid_klass: impl Fn(usize) -> bool,
                       references: Discovery, pending_references: *mut ju4) -> Self {
        let spaces = heap.spaces();
        let [old, from, eden] = spaces;
        let map = Compaction { old: LiveMap::new(old.0, old.1), young: LiveMap::new(heap.young_start(), eden.1.max(from.1)), spaces, pending_references };
        let mut marker = Marker { map, pending: Vec::with_capacity(1024), queue: [0; PREFETCHED], references: Some(references) };
        // SAFETY: see above.
        unsafe {
            for &root in roots {
                if marker.map.is_object(*root as usize, &valid_klass) { marker.reach(*root as usize); }
            }
            marker.evacuate_followers();
            let references = marker.references.take().expect("nothing took them");
            let mut head = *pending_references as usize;
            references.process(&mut marker, &mut head);
            *pending_references = head as ju4;
        }
        let mut map = marker.map;
        let top = map.old.summarize(old, old.0);
        let top = map.young.summarize(from, top);
        map.young.summarize(eden, top);
        map
    }

    #[inline(always)]
    fn map(&self, addr: usize) -> Option<&LiveMap> {
        if self.old.contains(addr) { Some(&self.old) } else if self.young.contains(addr) { Some(&self.young) } else { None }
    }

    /// Before anything moves.
    /// SAFETY: as `plan`.
    unsafe fn is_object(&self, addr: usize, valid_klass: &impl Fn(usize) -> bool) -> bool {
        addr.is_multiple_of(UNIT) && self.spaces.iter().any(|&(lo, hi)| addr >= lo && addr < hi)
            // SAFETY: a used part of the heap.
            && valid_klass(unsafe { (*(addr as *const Oop)).klass.address() })
    }

    /// The new address of the object at the old address `addr`, if it is alive.
    #[inline]
    pub fn forwardee(&self, addr: ju4) -> Option<ju4> {
        let addr = addr as usize;
        self.map(addr).filter(|map| map.is_live(addr)).map(|map| map.new_address(addr) as ju4)
    }

    /// Update the roots. Old and new addresses overlap, so each only once: `roots` can have a
    /// slot twice. Slots in `others` that aren't roots, and name an object that is alive, are
    /// put in `missed`, with the old and the new address.
    /// SAFETY: as `plan`, and nothing has moved.
    pub unsafe fn update_roots(&self, roots: &[*mut ju4], others: &[*mut ju4], valid_klass: impl Fn(usize) -> bool,
                               missed: &mut Vec<(*mut ju4, ju4, ju4)>) {
        let mut roots = roots.to_vec();
        roots.push(self.pending_references);
        roots.sort_unstable();
        roots.dedup();
        // SAFETY: see above.
        let forwardee = |v: ju4| if unsafe { self.is_object(v as usize, &valid_klass) } { self.forwardee(v) } else { None };
        for &slot in others {
            if roots.binary_search(&slot).is_ok() { continue; }
            // SAFETY: see above.
            let v = unsafe { *slot };
            if let Some(new) = forwardee(v) { missed.push((slot, v, new)); }
        }
        for root in roots {
            // SAFETY: see above.
            unsafe { if let Some(new) = forwardee(*root) { *root = new; } }
        }
    }

    /// Move the objects, and update their references. `allocate` gives the places in the old
    /// generation, from its bottom.
    /// SAFETY: as `plan`, once.
    pub(super) unsafe fn move_objects(&self, mut allocate: impl FnMut(usize) -> usize) {
        for (map, (lo, hi)) in [&self.old, &self.young, &self.young].into_iter().zip(self.spaces) {
            let mut at = lo;
            while let Some(object) = map.next_live(at, hi) {
                // SAFETY: a live object. All before it have moved, to places before its own.
                unsafe {
                    let slots = object_slots(object);
                    for_each_ref_slot(object, 0, usize::MAX, |p| {
                        let v = p.load();
                        if let Some(map) = self.map(v) {
                            debug_assert!(map.is_live(v), "a reference to {v:#x}, which wasn't reached");
                            p.store(map.new_address(v));
                        }
                    });
                    let to = allocate(slots);
                    debug_assert_eq!(to, map.new_address(object));
                    if to != object { std::ptr::copy(object as *const u64, to as *mut u64, slots); }
                    at = object + slots * SLOT;
                }
            }
        }
    }
}

/// Get the memory at `addr` into the cache, without waiting for it.
#[inline(always)]
fn prefetch(addr: usize) {
    // SAFETY: a hint, for any address.
    #[cfg(target_arch = "x86_64")]
    unsafe { std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(addr as *const i8); }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = addr;
}

/// How many objects are on their way into the cache.
const PREFETCHED: usize = 16;

/// Most of the time of marking is waiting for memory: the next object is rarely in the cache.
/// So the objects go from the stack through a short queue, and are prefetched when they
/// enter it (Cher, Hosking and Vitek, "Software prefetching for mark-sweep garbage
/// collection", ASPLOS 2004).
struct Marker {
    map: Compaction,
    /// References to objects that weren't marked when they were found. One can be there twice.
    pending: Vec<usize>,
    /// A ring; 0: nothing.
    queue: [usize; PREFETCHED],
    references: Option<Discovery>,
}

impl Marker {
    #[inline(always)]
    fn reach(&mut self, addr: usize) {
        if self.map.map(addr).is_some_and(|map| !map.is_live(addr)) { self.pending.push(addr); }
    }

    /// Mark the object, and find what it refers to.
    /// SAFETY: `addr` is an object in the heap.
    #[inline(always)]
    unsafe fn visit(&mut self, object: usize) {
        let map = if self.map.old.contains(object) { &mut self.map.old } else { &mut self.map.young };
        if map.is_live(object) { return; }
        // SAFETY: see above.
        unsafe {
            map.mark(object, object_slots(object) * SLOT);
            let discovered = reference_fields(object).filter(|fields| self.discover(object, fields));
            for_each_ref_slot(object, 0, usize::MAX, |p| {
                if discovered.is_some_and(|f| [f.referent, f.discovered].contains(&((p.addr() - object) as u32))) { return; }
                self.reach(p.load());
            });
        }
    }

    /// SAFETY: as `Discovery::discover`.
    #[inline(never)]
    unsafe fn discover(&mut self, object: usize, fields: &crate::class_loader::class_file::ReferenceFields) -> bool {
        let Some(mut references) = self.references.take() else { return false };
        // SAFETY: see above. Objects keep their addresses while this goes on.
        let is_discovered = unsafe { references.discover(object, fields, |referent| self.is_alive(referent)) };
        self.references = Some(references);
        is_discovered
    }
}

impl Tracer for Marker {
    fn is_alive(&self, addr: usize) -> bool { self.map.map(addr).is_none_or(|map| map.is_live(addr)) }
    fn keep_alive(&mut self, addr: usize) -> usize {
        self.reach(addr);
        addr
    }
    fn evacuate_followers(&mut self) {
        let (mut at, mut queued) = (0, 0);
        loop {
            let next = self.pending.pop();
            if let Some(object) = next { prefetch(object); queued += 1; } else if queued == 0 { return; }
            let object = std::mem::replace(&mut self.queue[at], next.unwrap_or(0));
            at = (at + 1) % PREFETCHED;
            if object != 0 {
                queued -= 1;
                // SAFETY: a reference in a live object, or a root that is an object.
                unsafe { self.visit(object); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: usize = 1 << 32;

    #[test]
    fn test_new_addresses() {
        // Objects and gaps of many sizes, by a simple generator; some span several blocks.
        let mut seed = 42u64;
        let mut random = |n: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as usize % n };
        let (mut objects, mut at) = (vec![], START);
        while at < START + (4 << 20) {
            let bytes = UNIT * (1 + if random(20) == 0 { random(300) } else { random(8) });
            if random(3) > 0 { objects.push((at, bytes)); }
            at += bytes;
        }
        let mut map = LiveMap::new(START, at);
        for i in (0..objects.len()).rev() { map.mark(objects[i].0, objects[i].1); }
        let to = START - (1 << 20);
        let top = map.summarize((START, at), to);
        let (mut next, mut found) = (to, START);
        for &(object, bytes) in &objects {
            assert_eq!(map.next_live(found, at), Some(object));
            assert_eq!(map.new_address(object), next);
            next += bytes;
            found = object + bytes;
        }
        assert_eq!(map.next_live(found, at), None);
        assert_eq!(top, next);
    }

    #[test]
    fn test_blocks() {
        let mut map = LiveMap::new(START, START + 4 * BLOCK);
        assert_eq!(map.next_live(START, START + 4 * BLOCK), None);
        // The end of a block, a whole one, and the beginning of the next.
        map.mark(START + BLOCK - UNIT, BLOCK + 2 * UNIT);
        assert_eq!(map.blocks, [1 << 31, u32::MAX as u64, 1, 0]);
        assert!(!map.is_live(START) && map.is_live(START + BLOCK) && !map.is_live(START + 2 * BLOCK + UNIT));
        assert!(!map.contains(START - 1) && !map.contains(START + 4 * BLOCK));
        // What is packed already stays.
        let mut map = LiveMap::new(START, START + 2 * BLOCK);
        map.mark(START, 3 * UNIT);
        map.mark(START + 4 * UNIT, BLOCK);
        assert_eq!(map.summarize((START, START + 2 * BLOCK), START), START + BLOCK + 3 * UNIT);
        assert_eq!((map.new_address(START), map.new_address(START + 4 * UNIT)), (START, START + 3 * UNIT));
    }
}
