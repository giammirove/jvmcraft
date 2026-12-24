use dashmap::DashMap;
use super::compressed_oops::NarrowOop;
use std::fmt;

use color_eyre::eyre::{eyre, Result};
use log::{debug, warn};

use super::arena::AllocToken;
/// The object spaces: HotSpot Serial's generations when there is a collector,
/// else one ever-growing arena.
pub(crate) use super::copygc::generations::GenHeap as HeapSpace;
use crate::{
    class_loader::{class_file, fields, loader::ClassLoader, methods},
    runtime::{errors, types},
    utils::*,
};

/// Public RSS-in-MB accessor for the GC heartbeat diagnostic (see mod.rs).
pub(crate) fn process_rss_mb() -> usize {
    let pid = std::process::id();
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output().ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|kb| kb / 1024)
        .unwrap_or(0)
}

/// The word written over the collected spaces under -XX:+ZapUnusedHeapArea
/// (HotSpot's heap mangling, badHeapWordVal). 8-aligned so that a slot holding
/// it survives an alignment check, and recognizable as a klass word (obj_klass
/// reports it).
pub(crate) const COPYGC_POISON_SENTINEL: u64 = 0xDEAD_F00D_DEAD_F008;
/// The class word of an object there.
pub(crate) const POISONED_KLASS: usize = COPYGC_POISON_SENTINEL as u32 as usize;

/// Class, name and descriptor of the call site; adapter; its appendix in the VmGlobal storage.
type VarHandleLink = (Box<str>, Box<str>, Box<str>, usize, u32);

/// Why memory ran out (Universe::out_of_memory_error_java_heap and _array_size).
#[derive(Copy, Clone)]
pub(crate) enum OutOfMemory { JavaHeap, ArraySize }

impl OutOfMemory {
    pub(crate) fn message(self) -> &'static str {
        match self {
            OutOfMemory::JavaHeap => "Java heap space",
            OutOfMemory::ArraySize => "Requested array size exceeds VM limit",
        }
    }
}

/// Object storage — inline Oop headers + fields.
///
/// Objects and arrays are allocated contiguously as `[Oop | fields...]` in
/// the GenHeap's chunked bump allocator. obj_ref IS the raw pointer to
/// the Oop header — `oop(ref)` is a simple deref, getfield is `data_ptr +
/// offset` (one cache line for header + first fields). No separate Oop table.
/// Matches HotSpot's oopDesc layout: header inline with instance data.
pub struct Heap {
    len: std::sync::atomic::AtomicUsize,
    field_arena: Box<HeapSpace>,
    /// The addresses of the loaded klasses, for the collector's root guard.
    klass_addrs: fxhash::FxHashSet<usize>,
    pub(crate) gc: super::gc::GcState,
    /// HotSpot `Universe::_preallocated_out_of_memory_error_avail_count`
    /// (-XX:PreallocatedOutOfMemoryErrorCount, default 4): how many heap OOMEs
    /// still get a filled-in stack trace before the shared default error.
    pub(crate) oome_prealloc_avail: std::sync::atomic::AtomicI32,
    /// VmGlobal OopStorage slot of the shared default "Java heap space" OOME
    /// (HotSpot `out_of_memory_errors()->obj_at(_oom_java_heap)`): thrown once
    /// the preallocated ones are used up, never carries a backtrace.
    oome_default_slots: [std::sync::Mutex<Option<u32>>; 2],
    /// InstanceKlass::_initialization_error_table: the VmGlobal slots of the errors.
    initialization_errors: std::sync::Mutex<std::collections::HashMap<String, u32>>,
    /// Linked VarHandle access-mode call sites (HotSpot: the invokehandle CP
    /// cache entry's adapter Method* + resolved_references appendix). Keyed by
    /// (caller class, access-mode name, symbolic descriptor) -> (adapter
    /// `*const MethodInfo`, VmGlobal OopStorage slot of the AccessDescriptor).
    /// Keyed by an FxHash of the triple (lookup allocates nothing); each bucket
    /// holds the full key for verification.
    varhandle_links: DashMap<u64, Vec<VarHandleLink>, std::hash::BuildHasherDefault<fxhash::FxHasher>>,
    classes: DashMap<String, ju4>,
    static_classes: DashMap<String, ju4>,
    /// HotSpot's StringTable: it doesn't keep the strings.
    strings: DashMap<String, ju4>,
    pub(crate) pending_references: super::pending_references::PendingReferences,
    alloc_lock: crate::runtime::sync::ReentrantMutex,
    /// There is a compiler, whose code can assume that a class that isn't initialized
    /// has no instances.
    #[cfg(jit)]
    pub(crate) has_compiler: bool,
    /// VM-global oops, which the collector finds through `strong_oops_do`.
    oop_storage: super::oopstorage::OopStorageSet,
    /// HotSpot Universe::_typeArrayKlasses[T_LONG+1]: 8 pre-resolved primitive
    /// array ClassFile pointers (indices: Z=0 C=1 F=2 D=3 B=4 S=5 I=6 J=7).
    /// Populated once via init_prim_array_klasses; alloc_array_primitive indexes
    /// this table instead of resolving through the ClassLoader on every alloc.
    prim_array_klasses: [types::KlassPtr; 8],
    /// Klass of Object[]; null until first used.
    object_array_klass: types::KlassPtr,
    /// Raw pointer to the ClassLoader (lives in SharedJVM, stable for process
    /// lifetime). Used by alloc_array to resolve ref-array klasses without
    /// threading a loader through every caller.
    loader_ptr: *mut ClassLoader,
    /// CORRECTNESS CHECKER (the JVMCRAFT_STW_MISSED_ROOT_CHECK env). When true, after every evacuation the
    /// collector conservatively scans EVERY frame + scratch slot of every thread
    /// and panics if any still points at a FORWARDED (live, evacuated) from-space
    /// object — a reference the precise root scan missed and left dangling. This
    /// turns the moving-GC "stale ref" bug class into a DETERMINISTIC failure AT
    /// THE GC (naming the method/bci), instead of a rare read-after-free crash
    /// minutes later in unrelated code.
    pub(crate) verify_no_stale_roots: bool,
}

// SAFETY: GenHeap chunks are stable leaked memory; Oop/Slot are Send+Sync.
// All mutations to len happen under alloc_lock.
unsafe impl Send for Heap {}
unsafe impl Sync for Heap {}

impl fmt::Debug for Heap {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Heap(len={})", self.len.load(std::sync::atomic::Ordering::Relaxed))
    }
}


impl Heap {
    /// Acquire `alloc_lock` and run `f` with an `AllocToken` witness.
    ///
    /// This is the **only** way to construct an `AllocToken`, which is required
    /// to call any GenHeap allocator method (`alloc`) and any Heap allocator
    /// method that mutates `chunks` / `len` / `chunk_idx` / `chunk_top`. By
    /// keeping `AllocToken`'s constructor private to this module, the type
    /// system rejects any code path that tries to allocate without holding the
    /// lock — a discipline that was previously enforced only by convention and
    /// caused the concurrent_string_build flake (commit 8bb2096).
    #[inline]
    pub fn with_alloc_lock<R>(&mut self, f: impl FnOnce(&mut Heap, &AllocToken<'_>) -> R) -> R {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        f(self, &token)
    }

    /// No-op on the TLAB path. The old locked path bumped a single shared
    /// `AtomicUsize` per allocation; under 4-thread allocation that one
    /// cache line bounced between cores and capped scaling (alloc_4t stayed
    /// worse than alloc_1t even with a lock-free bump). `len` is only used for
    /// diagnostics + an unused hash seed — GC walks the arena for liveness and
    /// never reads it — so we simply stop maintaining it per-alloc. (A periodic
    /// or on-demand recount could restore the diagnostic if ever needed.)
    #[inline(always)]
    pub fn bump_len(&self) {}

    /// TLAB refill: under alloc_lock, reserve a fresh slab for a thread's TLAB.
    /// Returns `(start, end)` pointers. Size follows HotSpot's scheme:
    /// `clamp(tlab_capacity / (nof_threads * target_refills), MIN, MAX)`.
    /// `min_slab` is the slots needed by the allocation that triggered the
    /// refill — the slab is at least that big (so the retry always succeeds).
    pub fn tlab_refill(&mut self, nof_threads: usize, min_slab: usize) -> (*mut types::Slot, *mut types::Slot) {
        use super::arena::{MIN_TLAB_SLOTS, MAX_TLAB_SLOTS, TLAB_TARGET_REFILLS};
        // tlab_capacity: sized off the HARD heap max (-Xmx). Use `max`, not the
        // soft trigger threshold (which starts small and adapts) so TLAB sizing
        // tracks the heap size, not the GC cadence.
        let capacity_slots = self.gc.max / 8;

        let nof = nof_threads.max(1);
        let mut size = capacity_slots / (nof * TLAB_TARGET_REFILLS);
        size = size.clamp(MIN_TLAB_SLOTS, MAX_TLAB_SLOTS);
        // Ensure the triggering allocation fits.
        size = size.max(min_slab);
        if size > MAX_TLAB_SLOTS {
            // Oversized single object — give it an exact-fit slab.
            size = min_slab;
        }

        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        let start = self.field_arena.reserve_slab(&token, size);
        let end = unsafe { start.add(size) };
        (start, end)
    }


    /// The object spaces (for read-only checks like
    /// `is_valid_oop` from the GC oop-map cross-check).
    #[inline(always)]
    pub fn field_arena_box(&self) -> &HeapSpace {
        &self.field_arena
    }

    /// Raw ClassLoader pointer (for GC root-audit klass-validity checks).
    #[inline(always)]
    pub fn loader_ptr(&self) -> *mut ClassLoader {
        self.loader_ptr
    }
}

impl fmt::Display for Heap {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Heap({} objects)", self.len.load(std::sync::atomic::Ordering::Relaxed))
    }
}

impl Heap {
    #[inline(always)]
    pub fn heap_len(&self) -> usize {
        self.len.load(std::sync::atomic::Ordering::Acquire)
    }


    /// Allocate a zeroed array of `len` elements of `klass`, whose element type
    /// is `elem`. Returns its address.
    pub(crate) fn new_array(&mut self, klass: types::KlassPtr, elem: types::ElemType, len: usize) -> ju4 {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        let oop_ptr = self.field_arena.alloc(&token, klass, elem.array_slots(len));
        unsafe {
            (*oop_ptr).len = len as u32;
        }
        self.len.fetch_add(1, std::sync::atomic::Ordering::Release);
        oop_ptr as ju4
    }

    /// The array klass for `element_classname` and its element type.
    fn array_klass_and_elem(&self, element_classname: &str) -> (types::KlassPtr, types::ElemType) {
        let klass = self.resolve_array_klass(element_classname);
        let elem = match klass.get() {
            Some(cf) => cf.array_elem,
            // No klass before the loader is wired (bare-heap unit tests).
            None => crate::utils::PrimitiveType::from_name(element_classname)
                .and_then(|p| types::ElemType::of_array_name(&format!("[{}", p.descriptor())))
                .unwrap_or(types::ElemType::Ref),
        };
        (klass, elem)
    }

    /// Allocate an array holding `elements`.
    fn push_array_oop(&mut self, element_classname: &str, elements: &[types::Slot]) -> ju4 {
        let (klass, elem) = self.array_klass_and_elem(element_classname);
        let array_ref = self.new_array(klass, elem, elements.len());
        let base = types::Oop::elements(array_ref, elem);
        for (i, &v) in elements.iter().enumerate() {
            unsafe { elem.store(base, i, v); }
        }
        if elem == types::ElemType::Ref {
            // A very large array is allocated in the old generation.
            super::cardtable::mark_range(base as *const NarrowOop, elements.len());
        }
        array_ref
    }

    /// Allocate a byte[] holding `bytes`.
    pub fn alloc_byte_array(&mut self, bytes: &[u8]) -> ju4 {
        let (klass, elem) = self.array_klass_and_elem("B");
        let array_ref = self.new_array(klass, elem, bytes.len());
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), types::Oop::elements(array_ref, elem), bytes.len());
        }
        array_ref
    }

    /// Oversized allocation (object or array that exceeds a
    /// chunk). The TLAB fast path can't serve these — its slab reservation
    /// asserts `n <= CHUNK_SLOTS` — so the TLAB allocators delegate here. Goes
    /// through `field_arena.alloc`, which has a dedicated big-chunk path for
    /// `size > CHUNK_SLOTS`. `length`: of an array.
    pub fn alloc_big_oop(&mut self, klass: types::KlassPtr, size: usize, length: Option<u32>) -> ju4 {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        let oop_ptr = self.field_arena.alloc(&token, klass, size);
        unsafe {
            if let Some(length) = length { (*oop_ptr).len = length; }
        }
        self.len.fetch_add(1, std::sync::atomic::Ordering::Release);
        oop_ptr as ju4
    }


    /// Read the flat `Oop` header for `obj_ref`. obj_ref IS the raw address of
    /// the Oop slot (returned by push_oop). A simple pointer deref — no index
    /// arithmetic, no oop_base load. The 1:1 HotSpot analogue of `oopDesc* oop`.
    /// SAFETY: caller must pass a published, non-null obj_ref.
    #[inline(always)]
    pub fn oop(&self, obj_ref: ju4) -> types::OopHeader {
        types::OopHeader::of(unsafe { &*(obj_ref as *const types::Oop) })
    }

    /// Hot array accessor (RAW_ARRAY_HEAP_PLAN Step 4): read `(elements_ptr, len)`
    /// straight from the flat `Oop` header — NO `Instance` deref, NO enum match.
    /// The 1:1 analogue of HotSpot reading `arrObj->length()` + `arrObj->base(T)`
    /// at fixed oop offsets. The bytecode verifier guarantees the operand is an
    /// array, so no discriminant check is needed (matches Zero's `iaload`).
    /// SAFETY: caller passes a non-zero, published array `obj_ref` (the hot opcode
    /// checks arr_ref==0 → NPE first); element scale/sign is the opcode's, applied
    /// by the caller.
    #[inline(always)]
    pub fn array_header(&self, obj_ref: ju4) -> (*mut u8, usize) {
        let o = self.oop(obj_ref);
        (types::Oop::elements(obj_ref, o.klass.get().expect("an array").array_elem), o.len as usize)
    }

    pub fn new() -> Self {
        let field_arena = Box::new(HeapSpace::new());
        let oop_storage = super::oopstorage::OopStorageSet::new();
        let pending_references = super::pending_references::PendingReferences::new(oop_storage.storage(super::oopstorage::StorageId::VmGlobal).allocate(0));
        Heap {
            len: std::sync::atomic::AtomicUsize::new(0),
            gc: super::gc::GcState::new(field_arena.eden_capacity()),
            field_arena,
            klass_addrs: Default::default(),
            verify_no_stale_roots: std::env::var("JVMCRAFT_STW_MISSED_ROOT_CHECK").as_deref() == Ok("1"),
            oome_prealloc_avail: std::sync::atomic::AtomicI32::new(4),
            oome_default_slots: [const { std::sync::Mutex::new(None) }; 2],
            initialization_errors: Default::default(),
            varhandle_links: DashMap::default(),
            classes: DashMap::with_capacity(4096),
            static_classes: DashMap::with_capacity(4096),
            strings: DashMap::with_capacity(8192),
            pending_references,
            alloc_lock: crate::runtime::sync::ReentrantMutex::new(),
            #[cfg(jit)]
            has_compiler: false,
            oop_storage,
            prim_array_klasses: [types::KlassPtr::null(); 8],
            object_array_klass: types::KlassPtr::null(),
            loader_ptr: std::ptr::null_mut(),
        }
    }

    /// True iff `addr` lies within the used part of the heap — not in a space
    /// that has been collected.
    pub fn arena_contains(&self, addr: usize) -> bool { self.field_arena.contains(addr) }

    /// Connect the arena's allocation path to the VM's safepoint polls
    /// (see GenHeap::note_growth). `self` must be at its final,
    /// stable address (inside the VM's boxed SharedJVM).
    pub(crate) fn attach_poll(&mut self, poll: &super::safepoint::SafepointPoll) {
        let gc = &self.gc as *const super::gc::GcState;
        self.field_arena.attach_poll(poll, gc);
        // A collection may already be due (stress mode, or a tiny threshold).
        if self.gc_needed() { poll.arm(super::safepoint::POLL_GC_NEEDED); }
    }

    pub fn gc_needed(&self) -> bool {
        // Stress mode (HotSpot -XX:+ScavengeALot) collects at every poll, so a bare
        // oop held across a safepoint faults at its read site.
        self.gc.stress || self.field_arena.eden_used() >= self.gc.threshold
    }

    /// Hard heap capacity in bytes (-Xmx, else HotSpot's ergonomic MaxHeapSize).
    pub fn max_heap_bytes(&self) -> usize {
        self.gc.max
    }

    /// CollectedHeap::capacity. Without a collector the heap only grows, and its
    /// capacity is what it has committed.
    pub fn capacity_bytes(&self) -> usize {
        self.field_arena.capacity_bytes()
    }

    /// Bytes currently allocated in the live arena (objects + issued TLABs).
    pub fn used_heap_bytes(&self) -> usize {
        self.field_arena.used_bytes()
    }

    /// Initial size, used, committed and maximum of eden, a survivor space and the old generation.
    pub(crate) fn pool_usage(&mut self) -> [[usize; 4]; 3] { self.with_alloc_lock(|heap, _| heap.field_arena.pool_usage()) }

    pub(crate) fn memory_usage(&mut self) -> (usize, usize) {
        self.with_alloc_lock(|heap, _| {
            let committed = heap.field_arena.capacity_bytes();
            (heap.field_arena.used_bytes(), committed)
        })
    }

    /// DIAGNOSTIC (JVMCRAFT_GC_HEARTBEAT=1): live arena bytes vs the GC threshold.
    /// Lets us see whether object allocation actually approaches -Xmx (→ GC should
    /// fire) or whether resident memory is growing OUTSIDE the field arena (native
    /// buffers, leaked from-space, fragmentation) where the threshold can't see it.
    pub fn gc_heartbeat(&self) -> (usize, usize) {
        (self.field_arena.used_bytes(), self.gc.max)
    }


    /// The VM's root slots. For a young collection, only those of the classes
    /// with modified oops (CLDScanClosure::do_cld). Returns the classes visited,
    /// each with where its slots end in `roots`; the first one's begin at the
    /// second value.
    fn collect_heap_roots(&mut self, full: bool, roots: &mut Vec<*mut ju4>) -> (Vec<(*const crate::class_loader::class_file::ClassFile, usize)>, usize) {
        let mut visited = Vec::new();
        // VM-global oops (boot unnamed module, …) are rooted
        // wholesale by walking the OopStorageSet — no per-field enumeration, so a
        // newly-added VM-global oop CANNOT become a missed root (D1). The set is
        // the fixed registry; strong_oops_do walks every registered storage's
        // live slots (completeness by construction; 1:1 HotSpot OopStorageSet).
        self.oop_storage.strong_oops_do(roots);
        for mut entry in self.classes.iter_mut() {
            roots.push(entry.value_mut() as *mut ju4);
        }
        for mut entry in self.static_classes.iter_mut() {
            roots.push(entry.value_mut() as *mut ju4);
        }
        if !self.loader_ptr.is_null() {
            let loader = unsafe { &mut *self.loader_ptr };
            // Module objects (live as long as the VM lives)
            loader.modulemanager.collect_gc_roots(roots);
        }
        let first = roots.len();
        if !self.loader_ptr.is_null() {
            let loader = unsafe { &mut *self.loader_ptr };
            // Class-associated oops (statics, resolved_references, resolved_indy,
            // jfr_config_ref) are rooted by asking EACH ClassFile to enumerate its
            // own oop slots — the class-metadata analog of HotSpot's
            // ClassLoaderData::oops_do + InstanceKlass oop-maps (D2). The list of
            // "which ClassFile fields hold oops" now lives WITH ClassFile
            // (ClassFile::oops_do), not in this distant loop, so a newly-added
            // oop-bearing class field is rooted by editing that method — it can't
            // silently drift out of sync with the struct. A ClassFile is Box-pinned
            // (never moves), so &class's slot addresses are stable roots.
            for class in loader.classes_iter_mut() {
                if full || class.has_modified_oops() {
                    class.oops_do(roots);
                    visited.push((&**class as *const _, roots.len()));
                }
            }
        }
        (visited, first)
    }

    /// CLDs are dirty while they have young references (G1HeapVerifier's
    /// VerifyCLDClosure): one in a class not marked is a store that skipped
    /// `record_modified_oops`.
    fn verify_modified_oops(&mut self) {
        if self.loader_ptr.is_null() { return; }
        let loader = unsafe { &mut *self.loader_ptr };
        let mut slots = Vec::new();
        for class in loader.classes_iter_mut() {
            if class.has_modified_oops() { continue; }
            slots.clear();
            class.oops_do(&mut slots);
            for &slot in &slots {
                let v = unsafe { *slot };
                if self.field_arena.is_in_young(v as usize) {
                    panic!("[COPYGC_VERIFY] class {} holds young {:#x} without modified oops", class.get_name(), v);
                }
            }
        }
    }

    /// Collect the heap (HotSpot SerialHeap::collect_at_safepoint): the young
    /// generation, or everything if that is asked for or a young collection
    /// could promote more than the old generation has room for.
    ///
    /// `thread_roots` are the threads' root slots; every root slot is updated to
    /// its object's new address. `oop_keys` are object addresses the caller uses
    /// as keys (the ObjectMonitor table); returns `(old, new)` for those that
    /// moved, and None as the new one for those that are gone.
    ///
    /// `conservative` are all the slots of all frames, for the missed-root check
    /// (`verify_no_stale_roots`; empty otherwise): any that names a moved object
    /// is reported in `missed_out`. They are only read. Such a slot may as well
    /// hold an int with the value of an address: only the slots the oop maps mark
    /// are references (frame::oops_interpreted_do).
    ///
    /// MUST run with the world stopped.
    pub fn collect(&mut self, what: super::gc::Collection, thread_roots: &mut Vec<*mut ju4>,
                   oop_keys: &[ju4],
                   conservative: &[*mut ju4],
                   missed_out: &mut Vec<(*mut ju4, ju4, ju4)>) -> Vec<(ju4, Option<ju4>)> {
        use crate::runtime::copygc::forward::{forwardee, is_forwarded};
        use crate::runtime::copygc::references::{Discovery, SoftReferencePolicy};
        use crate::runtime::copygc::{compact::Compaction, scavenge};
        use super::gc::Collection;
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let start = std::time::Instant::now();

        if self.gc.verify_before { self.verify_modified_oops(); }
        let full = what != Collection::Young || {
            self.field_arena.set_max(self.gc.max);
            !self.field_arena.young_collection_is_safe()
        };
        let (visited_classes, first_class_root) = self.collect_heap_roots(full, thread_roots);
        let roots_done = start.elapsed();

        let clears_soft_references = what == Collection::FullClearingSoftReferences;
        let references = Discovery::new(if clears_soft_references { SoftReferencePolicy::Always } else {
            SoftReferencePolicy::lru_max_heap(self.gc.max, self.gc.used_at_last_gc, self.gc.soft_reference_clock)
        });
        self.update_soft_reference_clock();
        let pending_references = self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).address(self.pending_references.slot());

        // Classes are never unloaded, so the set only changes when it grows.
        if !self.loader_ptr.is_null() {
            let loader = unsafe { &*self.loader_ptr };
            if self.klass_addrs.len() != loader.class_count() {
                self.klass_addrs = loader.collect_klass_addrs();
            }
        }

        let heap = &mut self.field_arena;
        heap.set_max(self.gc.max);
        heap.prologue();
        if self.gc.verify_before { heap.verify_remembered_set(); }
        let used = heap.used_ranges();
        let valid_klass = |k: usize| self.klass_addrs.contains(&k);

        // A young collection moves the objects at once, and leaves forwarding pointers in the
        // collected spaces until they are cleared below. A full one only decides where they go.
        let mut survivors = None;
        let mut compaction = None;
        if full {
            // SAFETY: the world is stopped.
            unsafe {
                let plan = Compaction::plan(heap, thread_roots, valid_klass, references, pending_references);
                plan.update_roots(thread_roots, conservative, valid_klass, missed_out);
                compaction = Some(plan);
            }
        } else {
            survivors = Some(scavenge::collect_young(heap, thread_roots, valid_klass, references, pending_references));
        }

        let heap_ref = &*heap;
        let is_collected = |v: ju4| used.iter().any(|&(lo, hi)| (lo..hi).contains(&(v as usize))) && (full || heap_ref.is_in_young(v as usize));
        // The new address of an object of the collected spaces, if it is alive.
        let forwarded = |v: ju4| -> Option<ju4> {
            if let Some(compaction) = &compaction { return compaction.forwardee(v); }
            let old = v as *const types::Oop;
            is_forwarded(old).then(|| forwardee(old))
        };
        if !full {
            // Frame slots that still name an object that has moved.
            for &slot in conservative {
                let v = unsafe { *slot };
                if !(v as usize).is_multiple_of(std::mem::size_of::<types::Slot>()) || !is_collected(v) { continue; }
                if let Some(new) = forwarded(v) { missed_out.push((slot, v, new)); }
            }
        }
        // WeakProcessor::weak_oops_do: what the VM knows without keeping it.
        let moved: Vec<(ju4, Option<ju4>)> = oop_keys.iter()
            .filter(|&&k| is_collected(k))
            .map(|&k| (k, forwarded(k)))
            .collect();
        let mut weak_handles = vec![];
        self.oop_storage.weak().oops_do(&mut weak_handles);
        for slot in weak_handles {
            // SAFETY: a slot of the storage, with the world stopped.
            unsafe { if is_collected(*slot) { *slot = forwarded(*slot).unwrap_or(0); } }
        }
        self.strings.retain(|_, string| {
            if !is_collected(*string) { return true; }
            let new = forwarded(*string);
            if let Some(new) = new { *string = new; }
            new.is_some()
        });

        // The collected spaces are garbage now, or become it.
        match (&compaction, &survivors) {
            // SAFETY: the world is stopped, and all that the VM knows is updated.
            (Some(compaction), _) => unsafe { heap.compact(compaction) },
            (None, Some(survivors)) => heap.finish_young_collection(survivors),
            (None, None) => unreachable!("one of the two has been done"),
        }
        // A class stays modified while it refers to the young generation.
        let mut begin = first_class_root;
        for (class, end) in visited_classes {
            let young = thread_roots[begin..end].iter().any(|&slot| heap.is_in_young(unsafe { *slot } as usize));
            unsafe { &*class }.set_modified_oops(young);
            begin = end;
        }
        self.gc.threshold = heap.eden_capacity();
        heap.sample_cost(start);
        self.gc.gc_count += 1;
        self.gc.times[full as usize] += start.elapsed();
        if full {
            self.gc.full_count += 1;
            self.gc.used_at_last_gc = heap.used_bytes();
        }
        if clears_soft_references { self.gc.clear_count += 1; }
        if self.gc.verify_after { heap.verify_heap(valid_klass); }
        if self.gc.trace {
            eprintln!("[COPYGC] #{} {} live={}KB {} roots={} ({:.2}ms) {:.2}ms",
                self.gc.gc_count, if full { "full" } else { "young" }, heap.used_bytes() / 1024,
                heap.trace_line(), thread_roots.len(), roots_done.as_secs_f64() * 1e3, start.elapsed().as_secs_f64() * 1e3);
        }
        moved
    }

    /// ReferenceProcessor::update_soft_ref_master_clock, and init_statics for the first time:
    /// also what SoftReference.get takes for the time.
    pub(crate) fn update_soft_reference_clock(&mut self) {
        let now = super::time::nano_time() / 1_000_000;
        if now <= self.gc.soft_reference_clock || self.loader_ptr.is_null() { return; }
        self.gc.soft_reference_clock = now;
        // SAFETY: the VM owns the loader.
        let Some(class) = unsafe { &*self.loader_ptr }.find_loaded_class("java/lang/ref/SoftReference") else { return };
        let Some(clock) = class.static_field_index("clock") else { return };
        // SAFETY: the address of the field.
        unsafe { &*class.static_field_addr(clock) }.store(types::Slot::long(now).0, std::sync::atomic::Ordering::Relaxed);
    }

    /// Universe::has_reference_pending_list
    pub(crate) fn has_pending_references(&self) -> bool { self.pending_list() != 0 }
    fn pending_list(&self) -> ju4 { self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).get(self.pending_references.slot()) }
    /// JVM_GetAndClearReferencePendingList
    pub(crate) fn take_pending_references(&mut self) -> ju4 {
        let slot = self.pending_references.slot();
        self.pending_references.set_pending(false);
        let storage = self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal);
        let list = storage.get(slot);
        storage.set(slot, 0);
        list
    }

    /// Wire the ClassLoader pointer (called once after SharedJVM construction).
    pub fn set_loader_ptr(&mut self, loader: &mut ClassLoader) {
        self.loader_ptr = loader as *mut ClassLoader;
    }

    /// Map a single-char primitive element descriptor to prim_array_klasses index.
    /// Returns None for non-primitive / multi-char classnames.
    fn prim_array_klass_index(classname: &str) -> Option<usize> {
        if classname.len() != 1 { return None; }
        match classname.as_bytes()[0] {
            b'Z' => Some(0), b'C' => Some(1), b'F' => Some(2), b'D' => Some(3),
            b'B' => Some(4), b'S' => Some(5), b'I' => Some(6), b'J' => Some(7),
            _ => None,
        }
    }

    /// The klass of the primitive arrays `newarray` makes for `atype` (JVMS
    /// Table 6.5.newarray-A; HotSpot Universe::typeArrayKlass). Null before
    /// bootstrap, or for an invalid type.
    #[inline]
    pub(crate) fn type_array_klass(&self, atype: u8) -> types::KlassPtr {
        // T_BOOLEAN(4) .. T_LONG(11) is the order of prim_array_klasses.
        self.prim_array_klasses.get((atype as usize).wrapping_sub(4)).copied().unwrap_or(types::KlassPtr::null())
    }

    /// Public klass resolver for the TLAB array fast path (no allocation, no lock).
    pub fn resolve_array_klass_pub(&self, classname: &str) -> types::KlassPtr {
        self.resolve_array_klass(classname)
    }

    /// The klass of Object[] (HotSpot Universe::objectArrayKlass).
    pub(crate) fn object_array_klass(&mut self) -> types::KlassPtr {
        if self.object_array_klass.is_null() {
            self.object_array_klass = self.resolve_array_klass("java/lang/Object");
        }
        self.object_array_klass
    }

    /// Resolve the array klass for a given element classname. Primitives use the
    /// pre-built table; reference types resolve through the ClassLoader.
    /// Returns KlassPtr::null() if the table/loader is not yet wired (bare-Heap
    /// unit tests); production paths always have them initialized.
    fn resolve_array_klass(&self, classname: &str) -> types::KlassPtr {
        if let Some(idx) = Self::prim_array_klass_index(classname) {
            let klass = self.prim_array_klasses[idx];
            if klass.is_null() { return klass; }
            return klass;
        }
        if self.loader_ptr.is_null() { return types::KlassPtr::null(); }
        let loader = unsafe { &mut *self.loader_ptr };
        let array_desc = if classname.starts_with('[') {
            format!("[{}", classname)
        } else {
            format!("[L{};", classname)
        };
        match loader.get(&array_desc) {
            Ok(klass) => types::KlassPtr::from_ref(klass),
            Err(_) => types::KlassPtr::null(),
        }
    }

    /// Populate the 8-entry primitive-array-klass table (HotSpot's
    /// Universe::_typeArrayKlasses). Called once during JVM bootstrap.
    /// Order: Z=0 C=1 F=2 D=3 B=4 S=5 I=6 J=7 (matches prim_array_klass_index).
    pub fn init_prim_array_klasses(&mut self, loader: &mut ClassLoader) {
        const PRIM_DESCS: [&str; 8] = ["[Z", "[C", "[F", "[D", "[B", "[S", "[I", "[J"];
        for (i, desc) in PRIM_DESCS.iter().enumerate() {
            let klass = loader.get(desc)
                .unwrap_or_else(|e| panic!("init_prim_array_klasses: failed to load {}: {}", desc, e));
            self.prim_array_klasses[i] = types::KlassPtr::from_ref(klass);
        }
    }

    /// Allocate a string
    ///
    /// # Arguments
    ///
    /// * `value` - String to allocate
    ///
    /// # Returns
    ///
    /// A `ju4` representing the object reference in the heap
    pub fn alloc_string(&mut self, loader: &mut ClassLoader, value: &str) -> Result<ju4> {
        if self.strings.contains_key(value) {
            debug!("ALREADY EXISTS {:?}", value);
            return Ok(*self
                .strings
                .get(value)
                .ok_or_else(|| eyre!("something went wrong in alloc string"))?);
        }

        let all_latin1 = value.chars().all(|c| (c as u32) <= 0xFF);

        let (arr, coder): (Vec<u8>, i32) = if all_latin1 {
            (value.chars().map(|c| c as u8).collect(), 0)
        } else {
            (value.encode_utf16().flat_map(u16::to_le_bytes).collect(), 1)
        };

        let str_ref = self.alloc_byte_array(&arr);

        let curr_ref = self.alloc_obj(loader, "java/lang/String")?;
        let string_obj = self.get_obj_view(curr_ref)?;

        string_obj.new_field("value", types::Slot::obj_ref(str_ref))?;
        string_obj.new_field("coder", types::Slot::int(coder))?;

        self.strings.insert(value.to_string(), curr_ref);

        Ok(curr_ref)
    }

    /// java_lang_String::create_from_unicode: a new String, which isn't interned.
    pub(crate) fn new_string(&mut self, loader: &mut ClassLoader, units: &[u16]) -> Result<ju4> {
        let is_latin1 = units.iter().all(|&u| u <= 0xFF);
        let bytes: Vec<u8> = if is_latin1 { units.iter().map(|&u| u as u8).collect() } else { units.iter().flat_map(|u| u.to_le_bytes()).collect() };
        let value = self.alloc_byte_array(&bytes);
        let string = self.alloc_obj(loader, "java/lang/String")?;
        let view = self.get_obj_view(string)?;
        view.put_field("value", types::Slot::obj_ref(value))?;
        view.put_field("coder", types::Slot::int(!is_latin1 as i32))?;
        Ok(string)
    }

    /// java_lang_String::as_unicode_string
    pub(crate) fn string_units(&self, string: ju4) -> Result<Vec<u16>> {
        let view = self.get_obj_view(string)?;
        let value = self.get_array_view(view.get_field("value")?.as_ref())?;
        Ok(if view.get_field("coder")?.as_int() == 0 { value.bytes().iter().map(|&b| b as u16).collect() }
           else { value.bytes().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() })
    }

    pub(crate) fn oop_storage(&self) -> &super::oopstorage::OopStorageSet { &self.oop_storage }

    /// Allocate a String from raw UTF-16 units, preserving lone surrogates that
    /// a Rust `&str` cannot represent (JVMS String literals are UTF-16; e.g.
    /// `\p{Cs}` regex tests match a lone-surrogate literal). Mirrors HotSpot's
    /// compact-string layout: LATIN1 (coder 0) if every unit fits in a byte,
    /// else UTF16 (coder 1). Interned by its lossy String key when that round-
    /// trips exactly; strings with lone surrogates skip the intern cache (their
    /// String key is lossy so it must not alias a different literal).
    pub fn alloc_string_utf16(&mut self, loader: &mut ClassLoader, units: &[u16]) -> Result<ju4> {
        // Determine an intern key. from_utf16 is Some(..) only when the units
        // form valid Unicode (no lone surrogate) — then it round-trips and is
        // safe to intern/dedup. Lone-surrogate literals get a fresh object.
        let key: Option<String> = String::from_utf16(units).ok();
        if let Some(k) = &key {
            if let Some(r) = self.strings.get(k) {
                return Ok(*r);
            }
        }

        let all_latin1 = units.iter().all(|&u| u <= 0xFF);
        let (arr, coder): (Vec<u8>, i32) = if all_latin1 {
            (units.iter().map(|&u| u as u8).collect(), 0)
        } else {
            (units.iter().flat_map(|u| u.to_le_bytes()).collect(), 1)
        };

        let str_ref = self.alloc_byte_array(&arr);
        let curr_ref = self.alloc_obj(loader, "java/lang/String")?;
        let string_obj = self.get_obj_view(curr_ref)?;
        string_obj.new_field("value", types::Slot::obj_ref(str_ref))?;
        string_obj.new_field("coder", types::Slot::int(coder))?;

        if let Some(k) = key {
            self.strings.insert(k, curr_ref);
        }
        Ok(curr_ref)
    }

    /// Allocate an instance of an already-resolved klass (HotSpot
    /// InstanceKlass::allocate_instance): the size comes from the klass, no
    /// lookup by name. The first allocation of a class computes its layout.
    pub fn alloc_obj_klass(&mut self, loader: &mut ClassLoader, class: &class_file::ClassFile) -> Result<ju4> {
        let size = match class.size_if_known() {
            Some(n) => n,
            None => return self.alloc_obj(loader, class.get_name()),
        };
        self.check_can_have_instances(class);
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        // alloc_lock is held by `_guard` above; safe to mint an AllocToken.
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        let oop_ptr = self.field_arena.alloc(&token, types::KlassPtr::from_ref(class), size);
        self.len.fetch_add(1, std::sync::atomic::Ordering::Release);
        Ok(oop_ptr as ju4)
    }

    /// Allocate an object
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class to instantiate
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated object
    pub fn alloc_obj(&mut self, loader: &mut ClassLoader, classname: &str) -> Result<ju4> {
        self.check_can_have_instances(loader.get(classname)?);
        self.alloc_with_layout_of(loader, classname)
    }

    /// Compiled code relies on it: see `has_compiler`.
    fn check_can_have_instances(&self, _class: &class_file::ClassFile) {
        #[cfg(jit)]
        debug_assert!(!self.has_compiler || _class.hierarchy.has_joined(), "an instance of {} before its initialization", _class.get_name());
    }

    fn alloc_with_layout_of(&mut self, loader: &mut ClassLoader, classname: &str) -> Result<ju4> {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        loader.field_layout(classname)?;
        let class = loader.get(classname)?;
        let size = class.field_layout().size;
        let klass = types::KlassPtr::from_ref(class);

        // Arena allocation (bump pointer — matches HotSpot TLAB fast path)
        // alloc_lock is held by `_guard` above; safe to mint an AllocToken.
        let token = AllocToken { _lock_evidence: std::marker::PhantomData };
        let oop_ptr = self.field_arena.alloc(&token, klass, size);
        self.len.fetch_add(1, std::sync::atomic::Ordering::Release);

        Ok(oop_ptr as ju4)
    }

    /// Get the component type of an array
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class<T> where T is an array type
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the class of the component type (i.e. Class<T> where T is the component type
    /// class)
    pub fn get_component_type(&mut self, loader: &mut ClassLoader, classname: &str) -> Result<ju4> {
        let comp_type = types::convert_array_descriptor_to_class_type(classname)?;

        if !self.has_class_instance(&comp_type) {
            self.alloc_class_obj(loader, &comp_type)?;
        }

        if !types::is_primitive(&comp_type) {
            let _ = loader.get(&comp_type)?;
        }

        let comp_class = self.get_class_instance(loader, &comp_type)?;

        Ok(comp_class.get_ref())
    }

    /// java_lang_Class::initialize_static_field: the static fields that have a constant as
    /// value, which they get with the mirror, before the class is initialized.
    fn static_constants(&mut self, loader: &mut ClassLoader, classname: &str) -> Result<Vec<(String, types::Slot)>> {
        use crate::class_loader::constant_pool::ConstantValueSlot;
        let constants = loader.get(classname)?.collect_static_constant_values();
        constants.into_iter().map(|(name, value)| Ok((name, match value {
            ConstantValueSlot::Int(i) => types::Slot::int(i),
            ConstantValueSlot::Long(l) => types::Slot::long(l),
            ConstantValueSlot::Float(f) => types::Slot::float(f),
            ConstantValueSlot::Double(d) => types::Slot::double(d),
            ConstantValueSlot::Str(s) => types::Slot::obj_ref(self.alloc_string(loader, &s)?),
        }))).collect()
    }

    /// Allocate a Class<T> object
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class to instantiate
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated object
    pub fn alloc_class_obj(&mut self, loader: &mut ClassLoader, classname: &str) -> Result<ju4> {
        if self.classes.contains_key(classname) {
            return Ok(*self
                .classes
                .get(classname)
                .ok_or_else(|| eyre!("something went wrong in alloc class obj"))?);
        }

        let mut fields: Vec<(&str, types::Slot)> = vec![];

        let mut component = None;
        if classname.starts_with("[") {
            let comp_ref = self.get_component_type(loader, classname)?;
            fields.push(("componentType", types::Slot::obj_ref(comp_ref)));
            component = Some(comp_ref);
        }

        let is_hidden = loader.find_loaded_class(classname).is_some_and(|c| c.is_hidden_class);

        let display_name = if let Some(p) = PrimitiveType::from_descriptor(classname) {
            p.name().to_string()
        } else if is_hidden {
            // HotSpot Klass::external_name -> convert_hidden_name_to_java: a
            // hidden class keeps the '/' before its suffix
            // ("java.lang.String$$StringConcat/0x..."), so getName() and
            // getPackageName() see the defining class's package. Converting
            // that '/' to '.' made the package "java.lang.String$$StringConcat"
            // and failed same-package access checks (JDK 25 StringConcatFactory
            // findConstructor on its hidden concat class from java.lang.String).
            let slash_pos = classname.rfind('/').unwrap_or(0);
            format!("{}{}", class_to_dotclass(&classname[..slash_pos]), &classname[slash_pos..])
        } else {
            class_to_dotclass(classname)
        };
        // The name of an array class has that of its elements.
        let component_name = component.map(|c| self.get_string(self.get_obj_view(c)?.get_field("name")?.as_ref())).transpose()?;
        let display_name = match component_name {
            Some(array) if array.starts_with('[') => format!("[{array}"),
            Some(class) if classname.ends_with(';') => format!("[L{class};"),
            _ => display_name,
        };
        let string_ref = self.alloc_string(loader, &display_name)?;

        fields.push(("name", types::Slot::obj_ref(string_ref)));

        let obj_ref = self.alloc_obj(loader, "java/lang/Class")?;

        let obj_mod = self.get_obj_view(obj_ref)?;

        for f in fields {
            obj_mod.new_field(f.0, f.1)?;
        }

        let app_cl = loader
            .get("java/lang/ClassLoader")
            .ok()
            .and_then(|c| c.get_static_field("scl").ok().copied());
        let is_user_class = !classname.starts_with("[")
            && !types::is_primitive(classname)
            && loader
                .modulemanager
                .get_module_by_class(classname)
                .map(|m| crate::runtime::modulemanager::is_classpath_module(m.get_name()))
                .unwrap_or(false);
        if is_user_class && app_cl.is_some() {
            obj_mod.put_field("classLoader", app_cl.unwrap())?;
        } else {
            // The loader that its module is defined to.
            let module = loader.modulemanager.get_module_by_class(classname).map_or(0, |m| m.get_obj_ref());
            let of_module = if module == 0 || is_hidden || types::is_primitive(classname) { types::Slot::NULL } else { self.get_obj_view(module)?.get_field("loader")? };
            obj_mod.put_field("classLoader", of_module)?;
        }

        if !is_hidden && !types::is_primitive(classname) && !classname.starts_with("[") {
            if let Ok(module) = loader.modulemanager.get_module_by_class(classname) {
                // On the classpath: the unnamed module of the application's loader.
                let module = match app_cl { Some(cl) if is_user_class && !cl.is_null() => self.get_obj_view(cl.as_ref())?.get_field("unnamedModule")?, _ => types::Slot::obj_ref(module.get_obj_ref()) };
                obj_mod.put_field("module", module)?;
            } else if let Ok(module) = loader.modulemanager.get_module_by_class("java/lang/Object") {
                obj_mod.put_field("module", types::Slot::obj_ref(module.get_obj_ref()))?;
            }
        } else {
            // Hidden classes and primitives, too (StackTraceElement.computeFormat asks for
            // the module). defineClass0 then gives a hidden class the module of its lookup
            // class.
            if let Ok(module) = loader.modulemanager.get_module_by_class("java/lang/Object") {
                obj_mod.put_field("module", types::Slot::obj_ref(module.get_obj_ref()))?;
            }
        }
        // java_lang_Class::create_mirror: an array class has the loader and the module of its
        // elements.
        if let Some(component) = component {
            let component = self.get_obj_view(component)?;
            for field in ["classLoader", "module"] { obj_mod.put_field(field, component.get_field(field)?)?; }
        }

        let is_basic_type = PrimitiveType::from_descriptor(classname).is_some() || types::is_primitive(classname);
        // java_lang_Class::create_mirror: the mirror records its Klass*
        // (create_basic_type_mirror leaves it null for primitives).
        let klass = if is_basic_type { None } else {
            let klass = loader.get(classname)? as *const crate::class_loader::class_file::ClassFile;
            types::CLASS_KLASS.write(&self.get_obj_view(obj_ref)?, types::Slot(klass as u64))?;
            Some(klass)
        };
        self.init_mirror_flags(loader, obj_ref, classname, is_basic_type)?;

        // Holds the static fields: no Java code sees it.
        let statics = if is_basic_type || classname.starts_with('[') { None } else { Some(self.alloc_with_layout_of(loader, classname)?) };
        let constants = if statics.is_some() { self.static_constants(loader, classname)? } else { vec![] };
        // Klass::set_java_mirror, once it is complete. Another thread may have made one
        // meanwhile: a class has only one, which its static synchronized methods lock.
        Ok(match self.classes.entry(classname.to_string()) {
            dashmap::Entry::Occupied(theirs) => *theirs.get(),
            dashmap::Entry::Vacant(place) => {
                if let Some(statics) = statics { self.static_classes.insert(classname.to_string(), statics); }
                if !constants.is_empty() {
                    let class = loader.get_mut(classname)?;
                    for (name, value) in constants { class.put_static_field(&name, value)?; }
                }
                // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
                if let Some(klass) = klass { unsafe { &*klass }.set_java_mirror(obj_ref); }
                *place.insert(obj_ref)
            }
        })
    }

    /// Allocate a Class<T> object for a primitive type
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class to instantiate
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated object
    pub fn alloc_primitive_class_obj(
        &mut self,
        loader: &mut ClassLoader,
        classname: &str,
    ) -> Result<ju4> {
        if self.classes.contains_key(classname) {
            return Ok(*self
                .classes
                .get(classname)
                .ok_or_else(|| eyre!("something went wrong in alloc class obj"))?);
        }

        let display_name = PrimitiveType::from_descriptor(classname)
            .map(|p| p.name())
            .unwrap_or(classname);
        let name_ref = self.alloc_string(loader, display_name)?;

        let obj_ref = self.alloc_obj(loader, "java/lang/Class")?;

        let obj_mod = self.get_obj_view(obj_ref)?;

        obj_mod.new_field("name", types::Slot::obj_ref(name_ref))?;
        obj_mod.put_field("classLoader", types::Slot::NULL)?;

        let module = loader
            .modulemanager
            .get_module_by_class("java/lang/Integer")?;

        obj_mod.put_field("module", types::Slot::obj_ref(module.get_obj_ref()))?;
        self.init_mirror_flags(loader, obj_ref, classname, true)?;

        Ok(*self.classes.entry(classname.to_string()).or_insert(obj_ref))
    }

    /// JDK 25+ `java.lang.Class` reads `modifiers` (getModifiers/isInterface)
    /// and `primitive` (isPrimitive) from fields instead of natives. HotSpot
    /// fills them when it creates the mirror: java_lang_Class::create_mirror
    /// does `set_modifiers(mirror, k->compute_modifier_flags())`, and
    /// create_basic_type_mirror sets PUBLIC|FINAL|ABSTRACT plus
    /// `set_is_primitive`. Older Class layouts (JDK 23) have neither field and
    /// use the natives, so set each field only if the layout declares it.
    fn init_mirror_flags(&mut self, loader: &mut ClassLoader, obj_ref: ju4, classname: &str, is_basic_type: bool) -> Result<()> {
        let (has_modifiers, has_primitive) = {
            let layout = self.get_obj_view(obj_ref)?;
            let layout = layout.layout();
            (layout.find_field_by_name("modifiers").is_some(), layout.find_field_by_name("primitive").is_some())
        };
        if has_modifiers {
            let modifiers = if is_basic_type {
                crate::class_loader::loader::BASIC_TYPE_MIRROR_MODIFIERS
            } else {
                loader.mirror_modifier_flags(classname)?
            };
            self.get_obj_view(obj_ref)?.put_field("modifiers", types::Slot::int(modifiers))?;
        }
        if has_primitive && is_basic_type {
            self.get_obj_view(obj_ref)?.put_field("primitive", types::Slot::int(1))?;
        }
        Ok(())
    }

    /// Allocate an array of non primitive types
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class of elements to instantiate (so if you want an array of
    ///   java/lang/Integer, you pass `java/lang/Integer` and NOT `[Ljava/lang/Integer;`
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated array
    pub fn alloc_array(
        &mut self,
        classname: &str,
        array: Vec<types::Slot>,
        size: usize,
    ) -> Result<ju4> {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        let classname = if classname.starts_with('L') && classname.ends_with(';') {
            &classname[1..classname.len() - 1]
        } else {
            classname
        };
        if types::is_primitive(classname) {
            return self.alloc_array_primitive(classname, array, size);
        }

        self.alloc_array_of(classname, array, size)
    }

    /// An array holding `array`, or `size` default elements if it is empty.
    fn alloc_array_of(&mut self, classname: &str, array: Vec<types::Slot>, size: usize) -> Result<ju4> {
        if !array.is_empty() {
            return Ok(self.push_array_oop(classname, &array));
        }
        let (klass, elem) = self.array_klass_and_elem(classname);
        Ok(self.new_array(klass, elem, size))
    }

    pub fn alloc_array_primitive(
        &mut self,
        classname: &str,
        array: Vec<types::Slot>,
        size: usize,
    ) -> Result<ju4> {
        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        self.alloc_array_of(classname, array, size)
    }

    /// Allocate an multi dimenstional array
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class of elements to instantiate (e.g. [[B to create a 2D array of bytes)
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated array
    pub fn alloc_multiarray(&mut self, classname: &str, dims: &[usize]) -> Result<ju4> {
        let classname = &get_array_element_class_name(classname);

        assert!(!dims.is_empty());

        if dims.len() == 1 {
            return self.alloc_array(classname, vec![], dims[0]);
        }

        let first_dim = dims[0];
        let rest_dims = &dims[1..];

        let mut elements: Vec<types::Slot> = Vec::with_capacity(first_dim);

        for _ in 0..first_dim {
            let element_ref = self.alloc_multiarray(classname, rest_dims)?;
            elements.push(types::Slot::obj_ref(element_ref));
        }

        let lock_ptr = &self.alloc_lock as *const crate::runtime::sync::ReentrantMutex;
        let _guard = unsafe { &*lock_ptr }.lock();
        Ok(self.push_array_oop(classname, &elements))
    }

    /// Allocate a java/lang/reflect/Field
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `classname` - Class of elements to instantiate
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated array
    pub fn alloc_reflect_field(
        &mut self,
        loader: &mut ClassLoader,
        classname: &str,
        field: &fields::FieldInfo,
    ) -> Result<ju4> {
        warn!("alloc reflec field not fully implemented");
        let obj_ref = self.alloc_obj(loader, "java/lang/reflect/Field")?;

        let class_ref = self.get_class_instance(loader, classname)?.get_ref();
        let name_ref = self.alloc_string(loader, &class_to_dotclass(field.get_name()))?;
        let type_class_ref = self
            .get_class_instance(loader, &descriptor_to_classname(field.get_descriptor()))?
            .get_ref();
        let obj = self.get_obj_view(obj_ref)?;

        obj.put_field("clazz", types::Slot::obj_ref(class_ref))?;
        obj.put_field("name", types::Slot::obj_ref(name_ref))?;
        obj.put_field("type", types::Slot::obj_ref(type_class_ref))?;
        obj.put_field(
            "modifiers",
            types::Slot::int(field.get_access_flags() as i32),
        )?;
        let signature = match field.get_generic_signature(loader.get(classname)?).map(str::to_owned) {
            Some(gs) => types::Slot::obj_ref(self.alloc_string(loader, &gs)?),
            None => types::Slot::NULL,
        };
        let obj = self.get_obj_view(obj_ref)?;
        obj.put_field("signature", signature)?;

        let raw_ann_data = field.get_raw_annotations().map(|b| b.to_vec());
        if let Some(raw_ann) = raw_ann_data {
            let ann_elements: Vec<types::Slot> = raw_ann
                .iter()
                .map(|&b| types::Slot::int(b as i8 as i32))
                .collect();
            let ann_len = ann_elements.len();
            let ann_array_ref = self.alloc_array("B", ann_elements, ann_len)?;
            self.get_obj_view(obj_ref)?
                .put_field("annotations", types::Slot::obj_ref(ann_array_ref))?;
        }

        Ok(obj_ref)
    }

    /// Check if a ref is valid (non-zero and within bounds).
    pub fn is_valid_ref(&self, obj_ref: ju4) -> bool {
        obj_ref != 0 && (obj_ref as usize).is_multiple_of(std::mem::align_of::<types::Oop>())
    }

    /// Receiver klass for an object ref (the Oop.klass) — null for arrays (klass
    /// null) or an out-of-range ref. Lets callers that only need "is this object
    /// of klass K" read the flat Oop instead of matching the Instance enum.
    #[inline(always)]
    pub fn obj_klass(&self, obj_ref: ju4) -> *const crate::class_loader::class_file::ClassFile {
        if !self.is_valid_ref(obj_ref) {
            return std::ptr::null();
        }
        let klass = self.oop(obj_ref).klass.address();
        if klass == POISONED_KLASS {
            // The object was collected and the space it was in mangled: a stale
            // reference survived a collection. Report it here, where it is read.
            panic!("[COPYGC_POISON] stale reference {:#x} into a collected space (GC #{})",
                obj_ref, self.gc.gc_count);
        }
        klass as *const crate::class_loader::class_file::ClassFile
    }

    /// Identity hash for any heap ref (object or array).
    pub fn obj_hash(&self, obj_ref: ju4) -> u32 {
        if !self.is_valid_ref(obj_ref) {
            return 0;
        }
        // SAFETY: the header of a live object.
        unsafe { &*(obj_ref as *const types::Oop) }.identity_hash()
    }

    /// Classname for any heap ref (object via Oop.klass, array via its struct).
    /// Cold path (debugger / diagnostics); avoids matching the Instance enum at
    /// the call site. Returns "?" for an invalid ref.
    pub fn classname_of(&self, obj_ref: ju4) -> &str {
        if !self.is_valid_ref(obj_ref) {
            return "?";
        }
        let o = self.oop(obj_ref);
        let kptr = o.klass.as_ptr();
        if kptr.is_null() { "?" } else { unsafe { &*kptr }.get_name() }
    }

    /// Object accessor returning a `Copy` `ObjectView` built from the flat Oop
    /// header (INSTANCE_ENUM_RETIREMENT) — the sole object accessor now (the old
    /// get_obj_instance[_mut]/try_get_obj_instance returning &ObjectInstance are
    /// retired). Same validity checks + WrongInstance error shape. Debug builds
    /// cross-check the View's reads against the ObjectInstance struct (kept until
    /// the struct itself is deleted in D2b).
    pub fn get_obj_view(&self, obj_ref: ju4) -> Result<types::ObjectView> {
        if obj_ref == 0 {
            return Err(eyre!("NullPointerException"));
        }
        if !self.is_valid_ref(obj_ref) {
            return Err(eyre!("ObjRef not found in heap: {:?}", obj_ref));
        }
        let o = self.oop(obj_ref);
        if o.is_array() {
            // Don't call classname_of here: if this is a WILD ref (garbage/torn
            // klass that merely passed is_array), dereferencing its klass name
            // SEGVs. Report the raw header instead — HotSpot is_oop discipline.
            let kname = o.klass.get()
                .filter(|c| c.get_name().starts_with('['))
                .map(|c| c.get_name());
            return Err(eyre!(errors::InternalError::General(match kname {
                Some(n) => format!(
                    "WrongInstance: expected object at ref {:#x}, got array ({}) in get_obj_view",
                    obj_ref, n),
                None => format!(
                    "wild object ref {:#x}: not a valid oop (klass={:#x} len={}) — \
                     corrupt/torn header or bad Unsafe base+offset",
                    obj_ref, o.klass.0, o.len),
            })));
        }
        Ok(types::ObjectView::new(obj_ref, o))
    }

    pub fn get_array_view(&self, obj_ref: ju4) -> Result<types::ArrayView> {
        if obj_ref == 0 {
            return Err(eyre!("NullPointerException"));
        }
        if !self.is_valid_ref(obj_ref) {
            return Err(eyre!("ArrayRef not found in heap: {:?}", obj_ref));
        }
        let o = self.oop(obj_ref);
        if !o.is_array() {
            return Err(eyre!(errors::InternalError::General(format!(
                "WrongInstance: expected array at ref {}, got object in get_array_view",
                obj_ref))));
        }
        // HotSpot-style is_oop guard: a real array klass has a `[`-prefixed name
        // and a plausible element count. A ref that passes is_array() but whose
        // klass name isn't an array descriptor (or whose len is the u32::MAX /
        // FORWARDED garbage pattern) is a WILD/torn reference — e.g. an Unsafe/
        // VarHandle base+offset that resolved to non-object memory, or a header
        // observed before its allocating store was visible. Reject it as a clean
        // error rather than reading garbage element data (which SEGVs downstream).
        let bad = o.len == u32::MAX
            || o.klass.get().map(|c| !c.get_name().starts_with('[')).unwrap_or(true);
        if bad {
            let kname = o.klass.get().map(|c| c.get_name()).unwrap_or("<null-klass>");
            return Err(eyre!(errors::InternalError::General(format!(
                "wild array ref {:#x}: not a valid array oop (klass={:#x} name={:?} \
                 len={}) — corrupt/torn header or bad Unsafe base+offset",
                obj_ref, o.klass.0, kname, o.len))));
        }
        Ok(types::ArrayView::new(obj_ref, o))
    }


    pub fn get_string(&self, obj_ref: ju4) -> Result<String> {
        // LOCATOR (JVMCRAFT_GC_PUTFIELD_GUARD=1): the `?`-classname reuse survivor is
        // a String (or its value byte[]) recycled under reuse and read here as
        // garbage. If the String obj OR its value array is OUTSIDE the current
        // arena, it's a stale post-GC ref — panic naming it BEFORE producing a
        // corrupt string, so the holder is caught deterministically (with GC_STRESS).
        if super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed)
            && obj_ref != 0 && !self.arena_contains(obj_ref as usize) {
            panic!("[GET_STRING_STALE] String obj_ref {:#x} is OUTSIDE the current \
                arena (stale post-GC ref) — the reuse `?` survivor: a String recycled \
                because a holder was not rooted/evacuated.", obj_ref);
        }
        let obj = self.get_obj_view(obj_ref)?;

        assert!(obj.get_classname() == "java/lang/String");

        let array_ref = obj.get_field("value")?.as_ref();
        if super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed)
            && array_ref != 0 && !self.arena_contains(array_ref as usize) {
            panic!("[GET_STRING_STALE] String {:#x} value byte[] {:#x} is OUTSIDE the \
                current arena (stale post-GC ref) — the reuse `?` survivor: the char \
                array was recycled (String rooted but its value field not updated, or \
                the String itself is a stale copy).", obj_ref, array_ref);
        }
        let coder = obj
            .get_field("coder")
            .map(|s| s.as_int() as u8)
            .unwrap_or(0);

        if array_ref == 0 {
            return Err(eyre!("String value field is null"));
        }

        let array = self.get_array_view(array_ref)?;

        if coder == 1 {
            let utf16: Vec<u16> = array.bytes().chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return Ok(String::from_utf16_lossy(&utf16));
        }

        let name = array.get_string()?;
        Ok(name)
    }

    /// Get class file from class ref Class<T>
    ///
    /// # Arguments
    ///
    /// * `class_ref` - reference id of the class in the heap
    ///
    /// # Returns
    ///
    /// Class file in Class<T>
    /// example: Class<String> -> class file of java/lang/String
    ///
    /// # Note
    ///
    /// does not work for primitive types
    pub fn get_class_from_class_obj<'a>(
        &'a self,
        loader: &'a mut ClassLoader,
        class_ref: ju4,
    ) -> Result<&'a class_file::ClassFile> {
        let k = self.mirror_klass(class_ref)?;
        if !k.is_null() {
            // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
            return Ok(unsafe { &*k });
        }
        let class_obj = self.get_obj_view(class_ref)?;

        let class_inner_name_ref = class_obj.get_field("name")?.as_ref();
        let class_inner_name = self.get_string(class_inner_name_ref)?;

        loader.get(&class_inner_name)
    }

    /// The mirror's klass (HotSpot java_lang_Class::as_Klass): null for a
    /// primitive mirror.
    pub fn mirror_klass(&self, class_ref: ju4) -> Result<*const crate::class_loader::class_file::ClassFile> {
        let mirror = self.get_obj_view(class_ref)?;
        let k = types::CLASS_KLASS.read(&mirror)
            .ok_or_else(|| eyre!("mirror_klass: {:#x} is not a java/lang/Class", class_ref))?;
        Ok(k.0 as *const crate::class_loader::class_file::ClassFile)
    }

    /// Internal name of the class a mirror stands for: its klass's name, or a
    /// primitive mirror's descriptor ("I", "V", ...). Reads the klass link
    /// (java_lang_Class::as_Klass); only primitive mirrors, which have no
    /// klass, are identified by their name string.
    pub fn mirror_name(&self, class_ref: ju4) -> Result<&str> {
        let k = self.mirror_klass(class_ref)?;
        if !k.is_null() {
            // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
            return Ok(unsafe { &*k }.get_name());
        }
        let class_obj = self.get_obj_view(class_ref)?;
        let name = self.get_string(class_obj.get_field("name")?.as_ref())?;
        PrimitiveType::from_name(&name)
            .map(|p| p.descriptor())
            .ok_or_else(|| eyre!("mirror {:#x} has no klass and is not primitive ({})", class_ref, name))
    }

    /// `mirror_class`, mutable: for static-field writes through a mirror
    /// (the same Box-pinned ClassFile ClassLoader::get_mut hands out).
    pub fn mirror_class_mut<'a>(&'a self, loader: &'a mut ClassLoader, class_ref: ju4) -> Result<&'a mut class_file::ClassFile> {
        let k = self.mirror_klass(class_ref)? as *mut class_file::ClassFile;
        if !k.is_null() {
            // SAFETY: Box-pinned ClassFile; statics are mutated under the same
            // discipline as ClassLoader::get_mut.
            return Ok(unsafe { &mut *k });
        }
        loader.get_mut(self.mirror_name(class_ref)?)
    }

    pub fn get_classname_from_class_obj(&self, class_ref: ju4) -> Result<String> {
        self.mirror_name(class_ref).map(|s| s.to_string())
    }

    /// The ClassFile a mirror stands for (java_lang_Class::as_Klass). A
    /// primitive mirror has no klass; it resolves to the loader's entry for
    /// its descriptor, as a by-name lookup of the mirror's name does.
    pub fn mirror_class<'a>(&'a self, loader: &'a mut ClassLoader, class_ref: ju4) -> Result<&'a class_file::ClassFile> {
        let k = self.mirror_klass(class_ref)?;
        if !k.is_null() {
            // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
            return Ok(unsafe { &*k });
        }
        loader.get(self.mirror_name(class_ref)?)
    }

    pub fn get_class_instance(
        &mut self,
        loader: &mut ClassLoader,
        classname: &str,
    ) -> Result<types::ObjectView> {
        if !self.has_class_instance(classname) {
            self.alloc_class_obj(loader, classname)?;
        }
        let class_ref = self
            .classes
            .get(classname)
            .ok_or_else(|| eyre!("ClassObject not found in heap: {:?}", classname))?;

        self.get_obj_view(*class_ref)
    }

    pub fn get_class_instance_mut(
        &mut self,
        classname: &str,
    ) -> Result<types::ObjectView> {
        let class_ref = *self
            .classes
            .get(classname)
            .ok_or_else(|| eyre!("ClassObject not found in heap: {:?}", classname))?;

        self.get_obj_view(class_ref)
    }

    pub fn has_class_instance(&self, classname: &str) -> bool {
        self.classes.contains_key(classname)
    }

    pub fn get_class_names_iter(&self) -> Vec<String> {
        self.classes.iter().map(|r| r.key().clone()).collect()
    }

    pub fn get_class_ref(&self, classname: &str) -> Option<ju4> {
        self.classes.get(classname).map(|r| *r)
    }

    /// Get the Class<T> mirror ref for a class (the java.lang.Class object)
    pub fn get_class_mirror_ref(&self, classname: &str) -> Result<ju4> {
        self.classes
            .get(classname)
            .map(|r| *r)
            .ok_or_else(|| color_eyre::eyre::eyre!("Class mirror not found for: {}", classname))
    }

    pub fn clone_instance(&mut self, obj_ref: ju4) -> Result<ju4> {
        if self.oop(obj_ref).is_array() {
            return Ok(self.clone_array(obj_ref));
        }
        self.clone_obj(obj_ref)
    }

    /// Clone an object purely from its Oop (no ObjectInstance struct): same klass,
    /// fresh identity hash, fresh arena field block with the source's field slots
    /// copied. alloc_lock covers field_arena.alloc + push (lock-discipline, see
    /// commit 8bb2096).
    pub fn clone_obj(&mut self, src_ref: ju4) -> Result<ju4> {
        let src = self.oop(src_ref);
        let klass = src.klass;
        let size = klass.get()
            .map(|k| k.field_layout().size)
            .ok_or_else(|| eyre!("clone_obj: object ref {} has null klass", src_ref))?;
        self.with_alloc_lock(|heap, token| {
            let oop_ptr = heap.field_arena.alloc(token, klass, size);
            // All after the header.
            let to = unsafe { (oop_ptr as *mut u8).add(types::INSTANCE_BASE_OFFSET) as *mut u32 };
            let from = (src_ref as usize + types::INSTANCE_BASE_OFFSET) as *const u32;
            let words = 2 * (size - super::arena::INSTANCE_HEADER_SLOTS);
            unsafe { std::ptr::copy_nonoverlapping(from, to, words); }
            super::cardtable::mark_range(to, words);
            heap.len.fetch_add(1, std::sync::atomic::Ordering::Release);
            Ok(oop_ptr as ju4)
        })
    }

    /// Clone an array: same klass, fresh hash, the source's elements.
    pub fn clone_array(&mut self, src_ref: ju4) -> ju4 {
        let src = self.oop(src_ref);
        let elem = src.klass.get().expect("clone_array: array without a klass").array_elem;
        let len = src.len as usize;
        let array_ref = self.new_array(src.klass, elem, len);
        let to = types::Oop::elements(array_ref, elem);
        unsafe { std::ptr::copy_nonoverlapping(types::Oop::elements(src_ref, elem), to, len << elem.log2_size()); }
        if elem == types::ElemType::Ref { super::cardtable::mark_range(to as *const NarrowOop, len); }
        array_ref
    }

    /// Allocate a java/lang/reflect/Method
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `declaring_classname` - Class of the method
    /// * `method` - Method to embed into java/lang/reflect/Method
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated java/lang/reflect/Method
    pub fn alloc_reflect_method(
        &mut self,
        loader: &mut ClassLoader,
        declaring_classname: &str,
        method: &methods::MethodInfo,
        method_slot: i32,
    ) -> Result<ju4> {
        let declaring_classname = &dotclass_to_class(declaring_classname);

        let param_types = method.get_descriptor();

        let generic_sig_ref = if let Some(gs) = method.get_generic_signature() {
            types::Slot::obj_ref(self.alloc_string(loader, gs)?)
        } else {
            types::Slot::NULL
        };

        let ret_type = get_return_type_descriptor(param_types);

        if !self.has_class_instance(&ret_type) {
            debug!("ALLOC {}", ret_type);
            if self.alloc_class_obj(loader, &ret_type).is_err() && !self.has_class_instance("java/lang/Object") {
                self.alloc_class_obj(loader, "java/lang/Object")?;
            }
        }

        let ret_class_obj_ref = if self.has_class_instance(&ret_type) {
            self.get_class_instance(loader, &ret_type)?.get_ref()
        } else {
            self.get_class_instance(loader, "java/lang/Object")?
                .get_ref()
        };

        let param_types = get_argument_classnames(param_types);

        let mut param_types_args: Vec<types::Slot> = vec![];

        for p in param_types {
            let p = &descriptor_to_classname(&p);

            if !self.has_class_instance(p) && self.alloc_class_obj(loader, p).is_err() {
                if !self.has_class_instance("java/lang/Object") {
                    self.alloc_class_obj(loader, "java/lang/Object")?;
                }
                let class = self.get_class_instance(loader, "java/lang/Object")?;
                param_types_args.push(types::Slot::obj_ref(class.get_ref()));
                continue;
            }

            let class = self.get_class_instance(loader, p)?;
            param_types_args.push(types::Slot::obj_ref(class.get_ref()));
        }

        let param_types_args_len = param_types_args.len();

        let param_array_ref =
            self.alloc_array("java/lang/Class", param_types_args, param_types_args_len)?;

        let method_obj_ref = self.alloc_obj(loader, "java/lang/reflect/Method")?;

        let class_obj_ref = self
            .get_class_instance(loader, declaring_classname)?
            .get_ref();

        let name_string_ref = self.alloc_string(loader, method.get_name())?;

        // exceptionTypes from the method's throws clause (resolved class names).
        // Non-null array required: Method.toString() iterates it for `throws`.
        let mut exc_args = vec![];
        for exc_name in method.get_thrown_exceptions() {
            if let Ok(c) = self.get_class_instance(loader, &exc_name) {
                exc_args.push(types::Slot::obj_ref(c.get_ref()));
            }
        }
        let exc_len = exc_args.len();
        let exception_types_ref = self.alloc_array("Ljava/lang/Class;", exc_args, exc_len)?;
        let method_instance = self.get_obj_view(method_obj_ref)?;

        method_instance.put_field("clazz", types::Slot::obj_ref(class_obj_ref))?;
        method_instance.put_field("slot", types::Slot::int(method_slot))?;
        method_instance.put_field("name", types::Slot::obj_ref(name_string_ref))?;
        method_instance.put_field(
            "modifiers",
            types::Slot::int(method.get_access_flags() as i32),
        )?;
        method_instance.put_field("parameterTypes", types::Slot::obj_ref(param_array_ref))?;
        method_instance.put_field("signature", generic_sig_ref)?;
        method_instance.put_field("returnType", types::Slot::obj_ref(ret_class_obj_ref))?;
        method_instance.put_field(
            "exceptionTypes",
            types::Slot::obj_ref(exception_types_ref),
        )?;

        let raw_ann_data = method.get_raw_annotations().map(|b| b.to_vec());
        let raw_param_ann_data = method.get_raw_parameter_annotations().map(|b| b.to_vec());
        let ann_default_data = method.get_annotation_default().map(|b| b.to_vec());
        if let Some(raw_ann) = raw_ann_data {
            let ann_elements: Vec<types::Slot> = raw_ann
                .iter()
                .map(|&b| types::Slot::int(b as i8 as i32))
                .collect();
            let ann_len = ann_elements.len();
            let ann_array_ref = self.alloc_array("B", ann_elements, ann_len)?;
            self.get_obj_view(method_obj_ref)?
                .put_field("annotations", types::Slot::obj_ref(ann_array_ref))?;
        }
        if let Some(param_ann) = raw_param_ann_data {
            let elements: Vec<types::Slot> = param_ann
                .iter()
                .map(|&b| types::Slot::int(b as i8 as i32))
                .collect();
            let len = elements.len();
            let arr_ref = self.alloc_array("B", elements, len)?;
            self.get_obj_view(method_obj_ref)?
                .put_field("parameterAnnotations", types::Slot::obj_ref(arr_ref))?;
        }
        if let Some(default_bytes) = ann_default_data {
            let def_elements: Vec<types::Slot> = default_bytes
                .iter()
                .map(|&b| types::Slot::int(b as i8 as i32))
                .collect();
            let def_len = def_elements.len();
            let def_array_ref = self.alloc_array("B", def_elements, def_len)?;
            self.get_obj_view(method_obj_ref)?
                .put_field("annotationDefault", types::Slot::obj_ref(def_array_ref))?;
        }

        Ok(method_obj_ref)
    }

    /// Store the boot loader's unnamed Module oop as a VM-global root. Held in
    /// the `VmGlobal` OopStorage (allocated once, then updated in place) so the
    /// collector roots it via `strong_oops_do` — NOT a bare `SharedJVM` field
    /// hand-scanned in the root set (that was the D0 missed-root gap). Returns the
    /// stable storage slot id, which the caller remembers for later reads.
    pub(crate) fn set_boot_unnamed_module(&mut self, slot: Option<u32>, oop: ju4) -> u32 {
        use super::oopstorage::StorageId;
        let id = match slot {
            Some(id) => id,
            None => return self.new_vm_global(oop),
        };
        self.oop_storage.storage(StorageId::VmGlobal).set(id, oop);
        id
    }

    /// JNIHandles::make_global for the VM's own use: the id of a new slot with `oop`.
    /// A global handle of the VM, by the id from `new_vm_global`.
    pub(crate) fn vm_global(&self, id: u32) -> ju4 { self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).get(id) }
    pub(crate) fn release_vm_global(&self, id: u32) {
        let storage = self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal);
        storage.release(storage.address(id));
    }
    pub(crate) fn new_vm_global(&self, oop: ju4) -> u32 { self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).allocate(oop) }

    /// InstanceKlass::get_initialization_error.
    pub(crate) fn initialization_error(&self, class_name: &str) -> Option<ju4> {
        let id = *self.initialization_errors.lock().unwrap_or_else(|p| p.into_inner()).get(class_name)?;
        Some(self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).get(id))
    }

    pub(crate) fn set_initialization_error(&mut self, class_name: &str, error: ju4) {
        let id = self.new_vm_global(error);
        self.initialization_errors.lock().unwrap_or_else(|p| p.into_inner()).insert(class_name.to_string(), id);
    }

    /// The shared default error (no backtrace) of a kind, created on first use and
    /// rooted in the VmGlobal OopStorage so the collector keeps/moves it.
    pub(crate) fn oome_default(&mut self, loader: &mut crate::class_loader::loader::ClassLoader, kind: OutOfMemory) -> Result<ju4> {
        use super::oopstorage::StorageId;
        let slot_lock = std::ptr::addr_of!(self.oome_default_slots[kind as usize]);
        let mut slot = unsafe { &*slot_lock }.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(id) = *slot {
            return Ok(self.oop_storage.storage(StorageId::VmGlobal).get(id));
        }
        let err = self.alloc_obj(loader, "java/lang/OutOfMemoryError")?;
        let id = self.new_vm_global(err);
        *slot = Some(id);
        let msg = self.alloc_string(loader, kind.message())?;
        let err = self.oop_storage.storage(StorageId::VmGlobal).get(id);
        self.get_obj_view(err)?.put_field("detailMessage", types::Slot::obj_ref(msg))?;
        Ok(err)
    }

    fn varhandle_link_key(caller: &str, name: &str, desc: &str) -> u64 {
        use std::hash::Hasher;
        let mut h = fxhash::FxHasher64::default();
        h.write(caller.as_bytes()); h.write_u8(0);
        h.write(name.as_bytes()); h.write_u8(0);
        h.write(desc.as_bytes());
        h.finish()
    }

    /// Look up a linked VarHandle call site: (adapter method ptr, appendix oop).
    pub(crate) fn varhandle_link_get(&self, caller: &str, name: &str, desc: &str) -> Option<(usize, ju4)> {
        let bucket = self.varhandle_links.get(&Self::varhandle_link_key(caller, name, desc))?;
        let &(_, _, _, mptr, slot) = bucket.iter()
            .find(|e| &*e.0 == caller && &*e.1 == name && &*e.2 == desc)?;
        Some((mptr, self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).get(slot)))
    }

    /// Publish a linked VarHandle call site. Like HotSpot's CP-cache
    /// `set_method_handle`, the first linker to publish wins; a racing loser
    /// gets the winner's entry. The appendix is rooted in VmGlobal storage.
    pub(crate) fn varhandle_link_put(&self, caller: &str, name: &str, desc: &str, mptr: usize, appendix: ju4) -> (usize, ju4) {
        use super::oopstorage::StorageId;
        let mut bucket = self.varhandle_links.entry(Self::varhandle_link_key(caller, name, desc)).or_default();
        let (m, slot) = match bucket.iter().find(|e| &*e.0 == caller && &*e.1 == name && &*e.2 == desc) {
            Some(e) => (e.3, e.4),
            None => {
                let id = self.new_vm_global(appendix);
                bucket.push((caller.into(), name.into(), desc.into(), mptr, id));
                (mptr, id)
            }
        };
        drop(bucket);
        (m, self.oop_storage.storage(StorageId::VmGlobal).get(slot))
    }

    /// Read a VM-global oop back from its storage slot (post-move safe — the
    /// collector updates the slot in place). The sanctioned read path for any
    /// VmGlobal oop; boot_loader_unnamed_module is currently write-only (no
    /// getUnnamedModule0 native yet), so this has no caller today.
    #[allow(dead_code)]
    pub(crate) fn get_vm_global(&self, slot: u32) -> ju4 {
        self.oop_storage.storage(super::oopstorage::StorageId::VmGlobal).get(slot)
    }

    /// Allocate a java/lang/Integer (java_lang_boxing_object::create). It isn't one
    /// of the shared ones that Integer.valueOf returns.
    ///
    /// # Arguments
    ///
    /// * `loader` - ClassLoader used to resolve the class to instantiate
    /// * `num` - Value of the integer
    ///
    /// # Returns
    ///
    /// A `ObjectRef` of the newly instantiated java/lang/Integer
    pub(crate) fn alloc_integer(&mut self, loader: &mut ClassLoader, num: i32) -> Result<ju4> {
        let obj_ref = self.alloc_obj(loader, "java/lang/Integer")?;
        let obj = self.get_obj_view(obj_ref)?;
        obj.put_field("value", types::Slot::int(num))?;
        Ok(obj_ref)
    }
}


#[cfg(test)]
mod tests {
    use crate::class_loader::loader::ClassLoader;
    use crate::runtime::heap::Heap;
    use crate::runtime::types;

    #[test]
    fn test_heap_new_starts_at_zero() {
        let heap = Heap::new();
        assert_eq!(heap.heap_len(), 0);
    }

    #[test]
    fn test_heap_alloc_obj_increments_ref() {
        let mut heap = Heap::new();
        let mut loader = ClassLoader::new();
        loader.load_class("java/lang/Object").unwrap();
        let ref1 = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        let ref2 = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        assert!(ref2 > ref1);
    }

    #[test]
    fn test_heap_null_ref_not_valid() {
        let heap = Heap::new();
        assert!(!heap.is_valid_ref(0));
    }

    #[test]
    fn test_heap_alloc_obj_classname() {
        let mut heap = Heap::new();
        let mut loader = ClassLoader::new();
        loader.load_class("java/lang/Object").unwrap();
        let obj_ref = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        assert_eq!(heap.classname_of(obj_ref), "java/lang/Object");
    }

    #[test]
    fn test_heap_array_alloc() {
        let mut heap = Heap::new();
        let arr_ref = heap.alloc_array_primitive("I", vec![], 5).unwrap();
        let o = heap.oop(arr_ref);
        assert_eq!(o.len, 5);
    }

    #[test]
    fn test_heap_vec_ordering() {
        let mut heap = Heap::new();
        let mut loader = ClassLoader::new();
        loader.load_class("java/lang/Object").unwrap();
        let r1 = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        let r2 = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        let r3 = heap.alloc_obj(&mut loader, "java/lang/Object").unwrap();
        let oop_size = types::INSTANCE_BASE_OFFSET as u64;
        assert_eq!(r2, r1 + oop_size);
        assert_eq!(r3, r2 + oop_size);
        assert!(heap.is_valid_ref(r1));
        assert!(heap.is_valid_ref(r2));
        assert!(heap.is_valid_ref(r3));
    }
}
