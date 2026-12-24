//! OopStorage / OopStorageSet — root completeness by construction (Part D1).
//!
//! 1:1 with HotSpot's `gc/shared/oopStorage.hpp` + `oopStorageSet.hpp`. The
//! problem this solves: a moving GC is correct iff
//! EVERY location holding a live oop across a collection is a scanned root or a
//! scanned object field. VM-global oops (not in any Java object field) were held
//! as bare `ju4`s and hand-enumerated in `collect_heap_roots` — an enumerated
//! list is incomplete by construction (any NEW bare-oop field is a silent missed
//! root until someone remembers to add it; that was `boot_loader_unnamed_module`).
//!
//! HotSpot removes the gap structurally: a VM oop can ONLY exist as a handle into
//! an OopStorage, and "the garbage collector must know about all OopStorage
//! objects" and iterates every allocated entry. The OopStorageSet is the fixed
//! registry; root scanning walks the set → every storage → every live slot. To
//! hold a VM oop you MUST allocate a slot in a registered storage, so no root can
//! be off-list.
//!
//! Scope (D1): STRONG, STW only. What the VM knows without keeping it (HotSpot's
//! weak storages) `Heap::collect` goes through after the reference processing:
//! the interned strings and the keys of the monitor table. There is no concurrent
//! iteration either (we run stop-the-world). Java-stack roots stay
//! precise-frame-scanned — HotSpot scans the Java stack the same way, NOT via
//! OopStorage; OopStorage is only for C-heap-held VM-global oops.

use crate::utils::ju4;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Slots of the first chunk. Each further one has twice as many as the one before, so that
/// a few hold all that a `u32` can name, and none ever moves.
const FIRST_CHUNK: u32 = 1024;
const CHUNKS: usize = 22;

/// A growable set of slots with references, which the collector takes as roots. A slot has an
/// id, and its address stays, so the collector can update it. Any thread can use it at any
/// time, also while others allocate (OopStorage has `_allocation_mutex` for that).
pub struct OopStorage {
    /// Diagnostic name (1:1 with HotSpot's per-storage name). Read by `name()`
    /// for future GC logging / the D-verify pass; no consumer yet.
    #[allow(dead_code)]
    name: &'static str,
    chunks: [OnceLock<Box<[AtomicU64]>>; CHUNKS],
    /// How many slots were ever used, and which of them are free again.
    used: Mutex<(u32, Vec<u32>)>,
}

impl OopStorage {
    pub fn new(name: &'static str) -> Self { OopStorage { name, chunks: [const { OnceLock::new() }; CHUNKS], used: Mutex::new((0, vec![])) } }

    /// The chunk of a slot, and its index there.
    fn place(id: u32) -> (usize, usize) {
        let chunk = (id / FIRST_CHUNK + 1).ilog2();
        (chunk as usize, (id - FIRST_CHUNK * ((1 << chunk) - 1)) as usize)
    }
    fn slot(&self, id: u32) -> &AtomicU64 {
        let (chunk, index) = Self::place(id);
        &self.chunks[chunk].get().expect("a slot that was allocated")[index]
    }

    /// OopHandle::OopHandle: the id of a new slot with `oop`.
    pub fn allocate(&self, oop: ju4) -> u32 {
        let mut used = self.used.lock();
        if let Some(id) = used.1.pop() {
            self.set(id, oop);
            return id;
        }
        let id = used.0;
        let (chunk, _) = Self::place(id);
        self.chunks[chunk].get_or_init(|| (0..(FIRST_CHUNK as usize) << chunk).map(|_| AtomicU64::new(0)).collect());
        self.set(id, oop);
        used.0 += 1;
        id
    }

    /// The slot at an address that `address` gave.
    fn id_at(&self, address: *const ju4) -> Option<u32> {
        let slot = address as *const AtomicU64;
        self.chunks.iter().map_while(OnceLock::get).enumerate().find(|(_, chunk)| chunk.as_ptr_range().contains(&slot))
            // SAFETY: both are in the same chunk.
            .map(|(i, chunk)| FIRST_CHUNK * ((1 << i) - 1) + unsafe { slot.offset_from(chunk.as_ptr()) } as u32)
    }

    /// OopStorage::release
    pub fn release(&self, address: *const ju4) {
        if !self.is_allocated(address) { return; }
        let id = self.id_at(address).expect("a slot of this storage");
        self.set(id, 0);
        self.used.lock().1.push(id);
    }

    /// OopStorage::allocation_status
    pub fn is_allocated(&self, address: *const ju4) -> bool {
        let used = self.used.lock();
        self.id_at(address).is_some_and(|id| id < used.0 && !used.1.contains(&id))
    }

    #[inline]
    pub fn get(&self, id: u32) -> ju4 { self.slot(id).load(Ordering::Acquire) }

    /// The address of a slot. It stays.
    pub(crate) fn address(&self, id: u32) -> *mut ju4 { self.slot(id).as_ptr() }

    #[inline]
    pub fn set(&self, id: u32, oop: ju4) { self.slot(id).store(oop, Ordering::Release) }

    /// Push the ADDRESS of every non-null slot as a GC root. The evacuator reads
    /// and rewrites the oop in place.
    pub fn oops_do(&self, roots: &mut Vec<*mut ju4>) {
        roots.extend((0..self.used.lock().0).map(|id| self.slot(id)).filter(|s| s.load(Ordering::Relaxed) != 0).map(AtomicU64::as_ptr));
    }

    #[allow(dead_code)] // diagnostic accessor; consumer arrives with D-verify logging
    pub fn name(&self) -> &'static str { self.name }
}

/// Stable identity of a storage within the set. Registration order is fixed at
/// `OopStorageSet::new`, so these indices never shift.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum StorageId {
    /// VM-global bare oops with no natural Java-object home: the boot loader's
    /// unnamed Module, etc. Slots are `allocate`d and their id stored by the client.
    VmGlobal = 0,
    /// JNI's global references.
    JniGlobal = 1,
}

/// The fixed registry the collector iterates — the structural completeness
/// guarantee. Registration (in `new`) is the ONLY way a storage exists, and
/// `strong_oops_do` walks EVERY storage's live slots, so a VM oop held in a
/// storage CANNOT be a missed root. Mirrors OopStorageSet.
pub struct OopStorageSet {
    strong: Vec<OopStorage>,
    /// JNI's weak global references. Not roots: the collector clears those whose object
    /// is gone.
    weak: OopStorage,
}

impl OopStorageSet {
    pub fn new() -> Self {
        // Registration is the ONLY way a storage joins the walk. Add new strong
        // VM-global oop storages here (and a StorageId variant) — never as a bare
        // ju4 hand-scanned in collect_heap_roots.
        let strong = vec![
            OopStorage::new("vm_global"),
            OopStorage::new("JNI Global"),
        ];
        OopStorageSet { strong, weak: OopStorage::new("JNI Weak") }
    }

    #[inline]
    pub fn storage(&self, id: StorageId) -> &OopStorage {
        &self.strong[id as usize]
    }

    pub fn weak(&self) -> &OopStorage { &self.weak }

    /// Root phase: hand the collector the address of every live slot in every
    /// registered strong storage. This is the completeness guarantee — no
    /// per-field enumeration, no chance of an off-list VM-global oop.
    pub fn strong_oops_do(&self, roots: &mut Vec<*mut ju4>) {
        for s in self.strong.iter() {
            s.oops_do(roots);
        }
    }
}

impl Default for OopStorageSet {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_threads_get_different_slots() {
        let storage = OopStorage::new("test");
        const EACH: u64 = 5000;
        std::thread::scope(|scope| {
            for t in 0..8u64 {
                let storage = &storage;
                scope.spawn(move || {
                    let ids: Vec<u32> = (0..EACH).map(|i| storage.allocate((t * EACH + i + 1) * 8)).collect();
                    for (i, &id) in ids.iter().enumerate() { assert_eq!(storage.get(id), (t * EACH + i as u64 + 1) * 8); }
                });
            }
        });
        let mut roots = vec![];
        storage.oops_do(&mut roots);
        assert_eq!(roots.len() as u64, 8 * EACH);
    }

    #[test]
    fn test_release() {
        let storage = OopStorage::new("test");
        let slots: Vec<*mut ju4> = (0..2000).map(|i| storage.address(storage.allocate(8 + i))).collect();
        assert!(storage.is_allocated(slots[1500]));
        storage.release(slots[1500]);
        storage.release(slots[1500]);
        assert!(!storage.is_allocated(slots[1500]));
        assert_eq!(storage.address(storage.allocate(4)), slots[1500]);
        assert!(!slots.contains(&storage.address(storage.allocate(4))));
        assert!(!storage.is_allocated(std::ptr::null()));
    }

    #[test]
    fn test_places() {
        assert_eq!(OopStorage::place(0), (0, 0));
        assert_eq!(OopStorage::place(1023), (0, 1023));
        assert_eq!(OopStorage::place(1024), (1, 0));
        assert_eq!(OopStorage::place(3071), (1, 2047));
        assert_eq!(OopStorage::place(3072), (2, 0));
    }
}
