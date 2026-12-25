mod bytecode;
mod backtrace;
mod exceptions;
mod frames;
mod hot_dispatch;
pub(crate) mod hot_ops;
mod intrinsics;
mod invoke;
mod stack_ops;
mod synchronizer;
mod threaded;

use crate::{
    class_loader::{
        class_file,
        constant_pool::{self, CpInfoInfoEnum},
        loader::ClassLoader,
    },
    internal_error, notimpl,
    runtime::{
        errors, frame, heap,
        nativememory::NativeMemory,
        types::{self},
    },
    utils::*,
};
use super::gc::Collection;
use super::oopmap::bytecodes::fast;
use color_eyre::eyre::{eyre, OptionExt, Result};
use fxhash::FxHashMap as HashMap;

use log::debug;
use std::{
    sync::{Arc, Mutex},
};
use tracing_subscriber::{filter, reload, Registry};

/// Klass::has_finalizer of the class of an object.
/// SAFETY: a live object.
#[inline(always)]
unsafe fn has_finalizer(object: ju4) -> bool {
    unsafe { &*(*(object as *const types::Oop)).klass.as_ptr() }.has_finalizer()
}

/// Access a SharedJVM field through the cached pointer.
/// SAFETY: `vm_ptr` points to SharedJVM inside Arc<RwLock<SharedJVM>>.
/// Thread safety relies on the single-execution-token model (one thread at a time).
/// The raw pointer splits borrows of disjoint fields without re-borrowing `self`.
macro_rules! vm {
    ($self:expr, $field:ident) => {{
        #[allow(unused_unsafe)] // also used where the code around is unsafe
        let field = unsafe { &mut (*$self.vm_ptr).$field };
        field
    }};
}
pub(crate) use vm;

/// Alias for vm! — kept for call sites that explicitly mark argument passing.
macro_rules! vm_mut {
    ($self:expr, $field:ident) => {{
        #[allow(unused_unsafe)] // also used where the code around is unsafe
        let field = unsafe { &mut (*$self.vm_ptr).$field };
        field
    }};
}
pub(crate) use vm_mut;

/// Direct access to non-RwLock fields on VmState (already internally synchronized).
/// Uses Arc::as_ptr to avoid borrowing `self`, allowing coexistence with vm!().
macro_rules! vm_direct {
    ($self:expr, $field:ident) => {
        unsafe { &(*std::sync::Arc::as_ptr(&$self.vm)).$field }
    };
}
pub(crate) use vm_direct;

/// Cached resolution of a MemberName object — avoids repeated heap reads.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedMemberName {
    // Arc<str> (not String) so the per-call cache-hit clone in
    // resolve_member_name_cached is 3 refcount bumps, not 3 heap allocations
    // + memcpy. This struct is returned on every invokeBasic/linkTo* dispatch.
    pub class: Arc<str>,
    pub name: Arc<str>,
    pub descriptor: Arc<str>,
    pub flags: i32,
    pub is_field: bool,
}

/// Shared JVM state (heap, class loader, etc.) — protected by a single RwLock in VmState.
/// All mutable access goes through the write guard cached on each JavaThread.
pub struct SharedJVM {
    /// The compiler, if there is one. First, so that its threads end before the
    /// classes go.
    #[cfg(jit)]
    pub(crate) compile_broker: Option<crate::compiler::broker::CompileBroker>,
    pub(crate) heap: heap::Heap,
    pub(crate) class_loader: ClassLoader,
    pub(crate) nativememory: NativeMemory,
    pub(crate) nativelibs: super::nativelibs::NativeLibManager,
    /// Classes whose initialization failed (HotSpot InstanceKlass
    /// initialization_error state). Read by every thread's init_class and
    /// written when a <clinit> fails, so it must be a concurrent set.
    pub(crate) erroneous_classes: dashmap::DashSet<String>,
    /// Where the user's classes are: java.class.path.
    pub(crate) class_path: std::sync::OnceLock<String>,
    pub(crate) next_thread_id: std::sync::atomic::AtomicI64,
    /// Storage slot id of the boot loader's unnamed Module oop in the heap's
    /// `VmGlobal` OopStorage (NOT the oop itself — the oop lives in the storage
    /// the collector roots wholesale; D1). `None` until first set.
    pub(crate) boot_loader_unnamed_module: Option<u32>,
    /// Universe::main_thread_group, in the same storage.
    pub(crate) main_thread_group: std::sync::OnceLock<u32>,
    /// The objects of java.lang.management, in the same storage: managers and pools.
    pub(crate) memory_beans: std::sync::OnceLock<[Vec<u32>; 2]>,
    pub(crate) logging_handle: Option<Arc<Mutex<reload::Handle<filter::LevelFilter, Registry>>>>,
    #[cfg(feature = "progress-logging")]
    pub(crate) trace_filter: Vec<String>,
    pub(crate) bootstrap_complete: std::sync::atomic::AtomicBool,
    /// Threads created during bootstrap (initPhase1-3), spawned after the VM
    /// is ready. Each carries its daemon flag: daemon threads (Reference
    /// Handler, Common-Cleaner, Finalizer) don't get a join handle, so
    /// join_all/DestroyJavaVM never waits on them (HotSpot semantics).
    pub(crate) deferred_threads: Vec<(bool, Box<dyn FnOnce() + Send>)>,
    /// Per-JVM flag for whether Thread.start0 actually spawns OS threads.
    /// Initialized from env JVMCRAFT_THREADS (default: enabled). Per-JVM so a
    /// test setting it to false on one JVM doesn't leak into another in the
    /// same process (env vars are global to the process).
    pub(crate) threads_enabled: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for SharedJVM {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedJVM").finish()
    }
}

/// Per-thread state (frames, arena, pending exception).
// What compiled code uses all the time comes first: small offsets take fewer bytes.
#[repr(C)]
pub struct JavaThread {
    /// Thread-local allocation buffer: bump-allocate objects without taking
    /// the global alloc_lock. Refilled (under the lock) when exhausted. Empty until the first allocation triggers a refill.
    pub(crate) tlab: super::arena::Tlab,
    #[cfg(jit)]
    pub(crate) compiled: crate::compiler::runtime::frames::CompiledState,
    pub(crate) frames: frame::FrameStack,
    pub(crate) arena: super::arena::FrameArena,
    pub(crate) pending_exception: Option<ju4>,
    pub(crate) counter: u64,
    /// STABLE VM-internal thread id (monotonic at construction), 1:1 with
    /// HotSpot keying threads by the native `Thread*`/osthread — NEVER by the
    /// movable Thread-mirror oop. The ThreadRegistry is keyed by this so a
    /// moving/copying GC that relocates the mirror can't shift a registry key
    /// (the reuse root-set bug: a daemon-coordinated STW skipped the main
    /// thread whose mirror-oop key had moved). The mirror oop lives in the
    /// registry as a rooted VALUE, updated in place. 0 = unassigned.
    pub(crate) vm_id: u64,
    pub(crate) thread_obj: types::Slot,
    pub(crate) scoped_value_cache: types::Slot,
    /// Async exception installed by another thread's handshake (HotSpot
    /// `JavaThread::install_async_exception`; today only
    /// ScopedMemoryAccess.closeScope0's ScopedAccessError). Written only while
    /// the world is stopped by the installer; thrown by this thread at its next
    /// safepoint poll (`take_async_exception`). A GC root. 0 = none.
    pub(crate) async_exception: types::Slot,
    /// The interpreter is at a poll: its top frame is before the instruction at its pc
    /// (`at_poll`). Everywhere else that a collection can find the thread, like a wait for
    /// a lock or for a class to be initialized, the frame is in the middle of one.
    pub(crate) is_at_poll: bool,
    /// The innermost native method running on this thread.
    pub(crate) native_frame: *const crate::native::native_args::NativeFrame,
    /// The innermost walk of a java.lang.StackWalker.
    pub(crate) stack_walk: *mut crate::native::java::lang::stackwalker::FrameStream,
    pub(crate) vm: Arc<super::sync::VmState>,
    /// Raw pointer to SharedJVM — stable for the lifetime of VmState (Box-pinned).
    pub(crate) vm_ptr: *mut SharedJVM,
    pub(crate) sync: Arc<super::sync::ThreadSync>,
    /// Cache of resolved MemberName objects, keyed by the MemberName's heap
    /// ref. A MemberName is immutable once resolved (its clazz/name/type never
    /// change), so resolving its class/name/descriptor/flags strings exactly
    /// once and reusing them is sound — and avoids the per-call
    /// get_classname_from_class_obj + get_string + descriptor-parse storm that
    /// dominates MethodHandle-heavy workloads (string concat, lambdas). This
    /// is our analogue of HotSpot caching the resolved Method* in the
    /// MemberName's vmtarget. Cleared on class redefinition (we don't support
    /// that, so it lives for the thread's lifetime).
    pub(crate) member_name_cache: HashMap<ju4, ResolvedMemberName>,
    /// Scratch GC roots — a minimal HotSpot-style HandleArea. Rust code that
    /// holds heap obj_refs in native locals across a safepoint (e.g.
    /// invokedynamic bootstrap building `factory_args`, then calling the
    /// bootstrap method which runs Java bytecode + GC) pushes them here so
    /// `collect_frame_roots` keeps them (and their transitive closure) alive.
    /// Use the `GcScratch` RAII guard (scratch_root / scratch_roots) which pops
    /// on drop. Only populated when `gc` is enabled.
    pub(crate) scratch_roots: Vec<ju4>,
    /// JNI local references.
    pub(crate) jni_handles: super::jni_handles::LocalHandles,
    /// Objects this thread holds fast-locked (HotSpot JavaThread::_lock_stack).
    /// See synchronizer.rs.
    pub(crate) lock_stack: super::sync::LockStack,
    /// Type-enforced "I am running Java" token (runtime::safepoint). Held for the
    /// duration of bytecode execution; a safepoint poll drops+reacquires it,
    /// which is mutually exclusive with the collector's `StoppedWorld`. `None`
    /// before the thread starts running Java and while it is in a blocking
    /// native (safepoint-safe). See safepoint.rs. In a `Cell` so the `&self`
    /// blocking-native transitions can release/re-acquire it without threading
    /// `&mut self` through every native call site — sound because a JavaThread's
    /// `heap_access` is only ever touched by its own owning thread.
    pub(crate) heap_access: std::cell::Cell<Option<super::safepoint::HeapAccess>>,
}

/// RAII GC-root handle (see `JavaThread::gc_root`). While alive, the pinned ref
/// is a scratch root (evacuated + updated in place by the copying collector);
/// `get()` reads the current, never-stale value. Pops its root on Drop. Analogous
/// to a HotSpot `Handle`. MUST NOT outlive the `JavaThread` (it holds a raw ptr,
/// only ever used on the owning thread; scoped to a native method body).
pub(crate) struct GcRoot {
    idx: usize,
    jt: *mut JavaThread,
}

impl GcRoot {
    /// The current heap ref — re-read from the rooted slot, so it reflects any
    /// relocation the collector performed since this handle was created.
    #[inline]
    pub(crate) fn get(&self) -> ju4 {
        // SAFETY: `jt` is the owning thread, used only on that thread; `idx` is a
        // valid scratch slot until this handle drops (roots pop in LIFO order and
        // the collector runs STW, so the Vec is never resized between get()s).
        unsafe { *(*self.jt).scratch_roots.as_ptr().add(self.idx) }
    }
}

impl Drop for GcRoot {
    #[inline]
    fn drop(&mut self) {
        // Pop this root (LIFO). truncate is a no-op if a longer-lived root was
        // pushed after us and not yet dropped — Rust's drop order guarantees
        // strict LIFO for stack-scoped handles, so idx is the current top.
        unsafe { (*self.jt).scratch_restore(self.idx); }
    }
}



/// RAII guard that pops every scratch root pushed after its creation `mark`, on
/// ANY exit (normal return, `?`-propagated error, or panic). Unlike a bare
/// `scratch_mark()`/`scratch_restore()` pair — which leaks the roots if an
/// intervening `?` early-returns — this makes the pin scope exception-safe by
/// construction. Used to bracket the reference args pinned across method
/// resolution in `call_and_resolve_method_impl` (the HotSpot HandleMark analogue).
pub(crate) struct ScratchScope {
    mark: usize,
    jt: *mut JavaThread,
}

impl Drop for ScratchScope {
    #[inline]
    fn drop(&mut self) {
        unsafe { (*self.jt).scratch_restore(self.mark); }
    }
}

impl std::fmt::Debug for JavaThread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JavaThread")
            .field("frames", &self.frames.len())
            .field("pending_exception", &self.pending_exception)
            .field("counter", &self.counter)
            .finish()
    }
}

// SAFETY: vm_ptr points into Box<SharedJVM> inside Arc<VmState> — stable for process lifetime.
// All threads run concurrently (like HotSpot). Java `synchronized` provides ordering.
unsafe impl Send for JavaThread {}

impl JavaThread {
    /// After a wait: the JVM may be gone.
    pub(crate) fn unwind_if_shut_down(&mut self) {
        if self.sync.is_shutdown() { Self::unwind_for_shutdown(); }
    }

    /// Unwind to the thread's entry point because its JVM is being dropped in a
    /// process that goes on (several JVMs in one test binary). Not an error, so
    /// it does not go through the panic hook. A process that ends with its JVM
    /// never gets here: see `destroy_vm`.
    #[cold]
    fn unwind_for_shutdown() -> ! {
        std::panic::resume_unwind(Box::new("thread shutdown"))
    }

    /// HotSpot Threads::destroy_vm, for a process about to exit: wait for the
    /// non-daemon threads, run the shutdown hooks, then stop the world for good.
    /// Daemon threads are not unwound; those running Java stop at a poll and
    /// those in native code block when they return from it.
    pub(crate) fn destroy_vm(&mut self) {
        // Safepoint-safe while we wait, so that a collection doesn't wait for us.
        self.transition_to_native(true);
        vm_direct!(self, thread_registry).join_all();
        self.transition_from_native();

        // JavaThread::invoke_shutdown_hooks. An exception from it is dropped.
        self.pending_exception = None;
        if let Err(e) = self.call_and_resolve_method("java/lang/Shutdown", "shutdown", "()V", &[]) {
            log::warn!("[JVM] Shutdown.shutdown: {}", e);
        }
        self.pending_exception = None;

        {
            self.claim_safepoint();
            self.drop_heap_access();
            let world = std::sync::Arc::clone(&self.vm.world);
            // Never released: this safepoint lasts until the process is gone.
            std::mem::forget(world.stop_the_world());
        }
    }

    /// Become the thread that runs the next VM operation, waiting out any that
    /// is in progress.
    fn claim_safepoint(&mut self) {
        while !vm_direct!(self, safepoint).try_start_gc() {
            self.drop_heap_access();
            while vm_direct!(self, safepoint).gc_in_progress.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::yield_now();
            }
            self.acquire_heap_access();
        }
    }

    /// TLAB fast-path object allocation. Bump-allocates `size` slots, header included.
    /// It is inside this thread's private TLAB, with NO lock. Only on TLAB
    /// exhaustion does it take alloc_lock (via tlab_refill). Returns the obj_ref.
    #[inline]
    pub(crate) fn tlab_alloc(&mut self, klass: types::KlassPtr, size: usize) -> ju4 {
        // Allocation is a safepoint poll point. The TLAB fast path bumps
        // lock-free, bypassing alloc_lock — so unlike the locked allocator it
        // does NOT block while a GC coordinator holds alloc_lock during a
        // collection. Park here (retire TLAB + submit roots) if a collection is
        // in progress, so this thread is stopped — and its live roots are
        // scanned — for the STW duration, exactly like a bytecode poll. Without
        // this, a thread still running Java when a (possibly daemon-triggered)
        // GC fires never submits its frame roots, so its live objects get swept;
        // and it keeps mutating the heap concurrently with the sweep. The locked
        // allocator can't hit this (it blocks on the alloc_lock the collector
        // holds), which is why this bug is gc+tlab-only.
        //
        // NOTE: the safepoint poll is NOT here — it is at the allocation BYTECODE
        // boundary (dispatch arm 0xbb..=0xbd) where the operand stack matches the
        // precise oop map. Polling here would park mid-bytecode (operands consumed,
        // result not yet pushed) → the stack matches no bci's map → a moving GC
        // mislabels/corrupts a slot. The boundary poll runs before every `new*`,
        // and the STW coordinator waits for this (IN_JAVA) thread to reach its
        // next boundary poll before evacuating, so a TLAB bump here never races a
        // live collection.
        let need_bytes = size * std::mem::size_of::<types::Slot>();

        // Oversized: a TLAB slab can't hold an object larger than a chunk
        // (reserve_slab asserts n <= CHUNK_SLOTS). Route to the locked big-object
        // allocator, which has a dedicated big-chunk path.
        if size > super::arena::MAX_TLAB_SLOTS {
            return vm!(self, heap).alloc_big_oop(klass, size, None);
        }

        // Fast path: bump inside the current TLAB.
        let top = self.tlab.top;
        debug_assert!(top.is_null() || (top as usize >= self.tlab.start as usize && top as usize <= self.tlab.end as usize),
            "tlab_alloc: stale tlab.top={top:p} outside [{:p},{:p})", self.tlab.start, self.tlab.end);
        if !top.is_null() && (top as usize) + need_bytes <= self.tlab.end as usize {
            let new_top = unsafe { top.add(size) };
            self.tlab.top = new_top;
            let oop = top as *mut types::Oop;
            unsafe { types::Oop::init_object(oop, klass, size); }
            vm!(self, heap).bump_len();
            return oop as ju4;
        }
        // Slow path: refill and retry.
        self.tlab_refill_and_alloc(klass, size)
    }

    /// TLAB fast-path PRIMITIVE-ARRAY allocation. `elem_count` elements, klass
    /// already resolved (an array klass). Bump-allocates header + elements and
    /// zeroes the element slots (reused arena memory isn't pre-zeroed). The Oop
    /// header's `len` is the element count (array convention), matching
    /// push_array_oop. Returns the array obj_ref.
    #[inline]
    pub(crate) fn tlab_alloc_array(&mut self, klass: types::KlassPtr, elem_count: usize) -> ju4 {
        // No safepoint poll here — see the note in tlab_alloc. The poll is at the
        // allocation bytecode boundary, where the operand stack matches the oop map.
        let elem = klass.get().expect("tlab_alloc_array: null klass").array_elem;
        let size = elem.array_slots(elem_count);
        let need_bytes = size * std::mem::size_of::<types::Slot>();

        // Oversized array (> a chunk): route to the locked big-object allocator
        // (TLAB slabs cap at CHUNK_SLOTS). len = element count; zero the payload.
        if size > super::arena::MAX_TLAB_SLOTS {
            return vm!(self, heap).alloc_big_oop(klass, size, Some(elem_count as u32));
        }

        let top = self.tlab.top;
        let oop_ptr = if !top.is_null() && (top as usize) + need_bytes <= self.tlab.end as usize {
            self.tlab.top = unsafe { top.add(size) };
            top as *mut types::Oop
        } else {
            // slow refill path returns a written-header Oop; redo for array.
            self.tlab_refill_slab(size);
            let t = self.tlab.top;
            self.tlab.top = unsafe { t.add(size) };
            t as *mut types::Oop
        };
        unsafe {
            types::Oop::init_object(oop_ptr, klass, size);
            (*oop_ptr).len = elem_count as u32;
        }
        vm!(self, heap).bump_len();
        oop_ptr as ju4
    }

    /// Bytes left in the current TLAB.
    #[inline(always)]
    fn tlab_room(&self) -> usize {
        (self.tlab.end as usize) - (self.tlab.top as usize)
    }

    /// Ensure the TLAB has room for `size` slots, refilling under the lock if
    /// not. Leaves `self.tlab.top` pointing at usable space. Cold.
    #[inline(never)]
    fn tlab_refill_slab(&mut self, size: usize) {
        self.retire_tlab_tail();
        let nof = vm_direct!(self, thread_registry).thread_count();
        let (start, end) = vm!(self, heap).tlab_refill(nof, size);
        self.tlab = super::arena::Tlab { top: start, end, start };
    }

    /// TLAB slow path: retire nothing (the old TLAB tail stays as-is until GC
    /// retires it), grab a fresh slab under the lock, then bump from it. Cold.
    #[inline(never)]
    fn tlab_refill_and_alloc(&mut self, klass: types::KlassPtr, size: usize) -> ju4 {
        // Retire the current TLAB's unused tail with a dead-filler so the GC
        // walker can skip it (the old slab stays in the arena, now walkable).
        self.retire_tlab_tail();

        let nof = vm_direct!(self, thread_registry).thread_count();
        let (start, end) = vm!(self, heap).tlab_refill(nof, size);
        self.tlab = super::arena::Tlab { top: start, end, start };

        // Now the fast path must succeed (slab >= size).
        let top = self.tlab.top;
        debug_assert!((top as usize) + size * 8 <= self.tlab.end as usize);
        self.tlab.top = unsafe { top.add(size) };
        let oop = top as *mut types::Oop;
        unsafe { types::Oop::init_object(oop, klass, size); }
        vm!(self, heap).bump_len();
        oop as ju4
    }

    /// `new` of an instance klass when the heap has room
    /// without a collection (HotSpot TemplateTable::_new's TLAB fast path).
    /// `None`: the caller takes InterpreterRuntime::_new (exec_new), which may
    /// collect or throw OutOfMemoryError.
    #[inline]
    pub(crate) fn new_instance_fast(&mut self, class: crate::class_loader::class_file::InitializedClass) -> Option<ju4> {
        let size = class.size_if_known()?;
        {
            // Room in the TLAB is already counted as used.
            let bytes = Self::bytes_of_slots(size);
            if self.tlab_room() < bytes {
                let max = vm!(self, heap).max_heap_bytes();
                if vm!(self, heap).used_heap_bytes().saturating_add(bytes) > max { return None; }
            }
        }
        Some(self.alloc_obj_fast(types::KlassPtr::from_ref(&class), size))
    }

    /// `new_instance_fast` for an array of `len` elements.
    #[inline]
    pub(crate) fn new_array_fast(&mut self, klass: &crate::class_loader::class_file::ClassFile, len: usize) -> Option<ju4> {
        {
            let bytes = Self::bytes_of_slots(klass.array_elem.array_slots(len));
            if self.tlab_room() < bytes {
                let max = vm!(self, heap).max_heap_bytes();
                if vm!(self, heap).used_heap_bytes().saturating_add(bytes) > max { return None; }
            }
        }
        Some(self.tlab_alloc_array(types::KlassPtr::from_ref(klass), len))
    }

    /// Bytecode `new` object allocation. Uses the per-thread TLAB when the
    /// `tlab` feature is on (lock-free fast path), else the locked Heap path.
    #[inline]
    pub(crate) fn alloc_obj_fast(&mut self, klass: types::KlassPtr, size: usize) -> ju4 {
        self.tlab_alloc(klass, size)
    }

    /// Give up the current TLAB. Its unused tail needs no filler: eden is never
    /// walked.
    pub(crate) fn retire_tlab_tail(&mut self) { self.tlab = super::arena::Tlab::empty(); }

    /// Collect GC roots from all frame locals + operand stack slots + per-thread
    /// caches. Returns raw pointers to each Slot's u64 value in the FrameArena.
    ///
    /// Under `copygc` (a MOVING collector) this delegates to the PRECISE
    /// GenerateOopMap-based collection — conservative full-stack scanning is
    /// unsound for a moving GC (a primitive that looks like an oop would be
    /// relocated). Under mark-sweep `gc` it stays conservative (over-retain-safe).
    pub(crate) fn collect_frame_roots(&mut self) -> Vec<*mut ju4> {
        self.collect_frame_roots_precise()
}

    pub(crate) fn collect_frame_roots_conservative(&mut self) -> Vec<*mut ju4> {
        let mut roots = Vec::with_capacity(256);
        let buf = self.arena.buf_mut();
        for frame in self.frames.iter() {
            // Locals
            for i in 0..frame.local_len {
                let idx = frame.local_start + i;
                if idx < buf.len() && buf[idx].0 != 0 {
                    roots.push(&mut buf[idx].0 as *mut u64);
                }
            }
            // Operand stack. Scan the FULL reserved stack region [stack_start,
            // stack_end), NOT just up to the live `stack_top`. `stack_top` is
            // register-pinned as `sp` in the dispatch loop (STACK_TOP_PINNING)
            // and written back to the frame only at some safepoints; a GC that
            // observes a stale (too-low) `stack_top` would miss a live ref just
            // above it (e.g. the operand a checkcast is about to read) and sweep
            // it. Scanning to stack_end is sound because mark only SETS bits on
            // addresses that pass the valid-oop + klass-in-metaspace filter — a
            // stale slot either names a currently-live object (correctly
            // retained) or a freed one (klass nulled → rejected). It never
            // mutates object data, so over-scanning can't corrupt; worst case is
            // bounded extra retention of a few stack-slot-width stale refs.
            let stack_end = frame.stack_end.min(buf.len());
            for slot in buf.iter_mut().take(stack_end).skip(frame.stack_start) {
                if slot.0 != 0 {
                    roots.push(&mut slot.0 as *mut u64);
                }
            }
        }
        // thread_obj
        if self.thread_obj.0 != 0 {
            roots.push(&mut self.thread_obj.0 as *mut u64);
        }
        if self.scoped_value_cache.0 != 0 {
            roots.push(&mut self.scoped_value_cache.0 as *mut u64);
        }
        if self.async_exception.0 != 0 {
            roots.push(&mut self.async_exception.0 as *mut u64);
        }
        // Scratch roots: heap refs held in native Rust locals across safepoints
        // (e.g. invokedynamic bootstrap args). See `scratch_roots` field.
        for v in self.scratch_roots.iter_mut() {
            if *v != 0 {
                roots.push(v as *mut ju4);
            }
        }
        roots.extend(self.jni_handles.oops_do());
        // Fast-locked objects (LockStack::oops_do).
        for v in self.lock_stack.oops_mut() {
            roots.push(v as *mut ju4);
        }
        // member_name_cache keys are MemberName heap refs (the resolved
        // vmentry MemberNames of MethodHandle chains). They must stay live: the
        // MH dispatch fast path looks them up by ref, and the MethodHandle/
        // LambdaForm machinery (incl. DirectMethodHandle$Accessor for record
        // component getters) is reachable through them. Cast &key to *mut is
        // safe — GC only reads the value (HashMap keys aren't relocated here).
        for k in self.member_name_cache.keys() {
            if *k != 0 {
                roots.push(k as *const ju4 as *mut ju4);
            }
        }
        roots
    }

    /// The index of the interpreter frame that stopped at a poll, before the
    /// instruction at its pc. None if the thread stopped anywhere else: all its frames are
    /// in the middle of an instruction then.
    fn frame_at_poll(&self) -> Option<usize> {
        if self.is_at_poll { self.frames.len().checked_sub(1) } else { None }
    }

    /// Where `frame`, one of this thread's, stopped.
    fn stopped_at(&self, frame: &frame::Frame) -> super::oopmap::cache::StoppedAt {
        use super::oopmap::cache::StoppedAt;
        let is_top = self.frames.last().is_some_and(|top| std::ptr::eq(top, frame));
        if self.is_at_poll && is_top { StoppedAt::Before(frame.pc) } else { StoppedAt::Within(frame.pc) }
    }

    /// Let `stop` wait for a collection or do one, with the interpreter's top frame before
    /// the instruction at its pc: the operands are on its stack and the result isn't.
    fn at_poll<T>(&mut self, stop: impl FnOnce(&mut Self) -> T) -> T {
        self.is_at_poll = true;
        let result = stop(self);
        self.is_at_poll = false;
        result
    }

    /// The slow path of the interpreter's polls (InterpreterRuntime::at_safepoint).
    fn safepoint_in_interpreter(&mut self) {
        self.at_poll(|thread| {
            if vm_direct!(thread, world).is_gc_pending() { thread.safepoint_park(); }
            if thread.poll_gc_needed() { thread.do_gc_stw(Collection::Young); }
        });
    }

    /// To be called where the thread can have to wait for another one, and so for a
    /// collection: -XX:+ScavengeWaitsALot collects there always. Who has a reference in a
    /// variable then fails each time, and not once in a thousand runs.
    #[inline]
    pub(crate) fn may_collect(&mut self) {
        if vm!(self, heap).gc.stress_waits && self.has_heap_access() { self.do_gc_stw(Collection::Young); }
    }

    /// PRECISE frame roots for the copying (moving) collector — only the slots
    /// the GenerateOopMap marks as references at each frame's bci, NOT the
    /// conservative full-stack scan. A moving GC MUST be precise: a primitive
    /// slot whose value happens to look like a from-space address would otherwise
    /// be "evacuated" and overwritten with a forwarding pointer, corrupting it.
    /// 1:1 with HotSpot (every frame has an oop map). Non-frame roots (thread_obj,
    /// scratch, member_name_cache) are exact refs already and are included as-is.
    ///
    /// If a method-less frame is encountered (no Method* → no precise map), it is
    /// a JVMCraft divergence (see feedback_always_1to1): we panic rather than
    /// silently corrupt — every frame must carry its Method*.
    pub(crate) fn collect_frame_roots_precise(&mut self) -> Vec<*mut ju4> {
        use crate::runtime::oopmap::cache::StoppedAt;
        let mut roots = Vec::with_capacity(256);
        // DIFFERENTIAL PROBE (JVMCRAFT_GC_ROOT_AUDIT=1): build a "valid in-arena
        // oop" predicate so we can flag any frame slot that holds a real oop but
        // the precise map did NOT mark as a reference — that is a missed root (its
        // object stays in the dropped from-space → post-resume corruption). Names
        // the exact method/bci/slot. Off by default (allocs the chunk-range set).
        let audit = std::env::var("JVMCRAFT_GC_ROOT_AUDIT").as_deref() == Ok("1");
        let trace = std::env::var("JVMCRAFT_COPYGC_TRACE").as_deref() == Ok("roots");
        let (audit_ranges, audit_klasses) = if audit {
            let ranges = vm!(self, heap).field_arena_box().used_ranges();
            let klasses = if !vm!(self, heap).loader_ptr().is_null() {
                unsafe { &*vm!(self, heap).loader_ptr() }.collect_klass_addrs()
            } else { Default::default() };
            (ranges, klasses)
        } else { (Vec::new(), Default::default()) };
        let is_oop = |v: u64| -> bool {
            if v == 0 || !(v as usize).is_multiple_of(std::mem::size_of::<types::Slot>()) { return false; }
            // in a from-space chunk?
            let p = v as usize;
            let in_arena = match audit_ranges.binary_search_by_key(&p, |&(lo, _)| lo) {
                Ok(_) => true, Err(0) => false,
                Err(i) => { let (lo, hi) = audit_ranges[i-1]; p >= lo && p < hi }
            };
            if !in_arena { return false; }
            let klass = unsafe { (*(v as *const types::Oop)).klass };
            audit_klasses.contains(&klass.address())
        };
        // Snapshot frame metadata (method/class/pc/slot bases) before borrowing buf.
        struct FM { method: *const crate::class_loader::methods::MethodInfo,
                    class: *const crate::class_loader::class_file::ClassFile,
                    pc: usize, local_start: usize, local_len: usize,
                    stack_start: usize, stack_top: usize, is_top: bool, name: String }
        let top_idx = self.frame_at_poll();
        let fms: Vec<FM> = self.frames.iter().enumerate().map(|(i, f)| FM {
            method: f.method_ptr(), class: f.class_file_ptr(), pc: f.pc,
            local_start: f.local_start, local_len: f.local_len,
            stack_start: f.stack_start, stack_top: f.stack_top,
            is_top: Some(i) == top_idx,
            name: if audit || trace || f.method_ptr().is_null() {
                format!("{}.{}{}", f.get_classname(), f.get_method_name(), f.get_method_type())
            } else { String::new() },
        }).collect();

        let buf = self.arena.buf_mut();
        for fm in &fms {
            if fm.method.is_null() || fm.class.is_null() {
                panic!("copygc: method-less frame {} at a moving-GC safepoint — \
                    every frame must carry its Method* for a precise oop map \
                    (1:1 HotSpot). See feedback_always_1to1 / COPYING_GC_PLAN.", fm.name);
            }
            let class = unsafe { &*fm.class };
            let method = unsafe { &*fm.method };
            // At a poll the top frame is before the instruction at its pc.
            // Any other frame is in the middle of an instruction (an invoke, or
            // one that initializes or loads a class), and the map is the one at
            // that instruction. Its operand stack ends at stack_top, which an
            // invoke sets below the arguments it hands to the callee: the callee's
            // locals root those. While the call is still being resolved the
            // arguments are below stack_top and are roots of this frame.
            let (at, live_stack_height) = if fm.is_top {
                (StoppedAt::Before(fm.pc), usize::MAX)
            } else {
                (StoppedAt::Within(fm.pc), fm.stack_top.saturating_sub(fm.stack_start))
            };
            let map = match class.mask_for(method, at) {
                Some(m) => m,
                // Unreachable bci (e.g. dead code) — no live refs to report.
                None => continue,
            };
            if trace {
                eprintln!("[PRECISE_ROOTS] {} pc={} local_refs={:?} stack_refs={:?} live_h={}",
                    fm.name, fm.pc, map.local_refs, map.stack_refs, live_stack_height);
            }
            for &li in &map.local_refs {
                let idx = fm.local_start + li;
                if idx < buf.len() && buf[idx].0 != 0 {
                    // OVER-APPROX AUDIT: a precise-map ref slot that does NOT hold
                    // a valid in-arena oop is a FALSE root — the evacuator will
                    // follow a primitive/garbage value as a pointer (SEGV in
                    // collect_copying). Name the method/pc/slot. (audit only; the
                    // check needs the arena-range + klass sets.)
                    if audit && !is_oop(buf[idx].0) {
                        eprintln!("[ROOT_AUDIT] OVER local#{} val={:#x} in {} pc={} \
                            (map marks it a ref but it is NOT an in-arena oop; \
                            map locals={:?})", li, buf[idx].0, fm.name, fm.pc, map.local_refs);
                    }
                    roots.push(&mut buf[idx].0 as *mut u64);
                }
            }
            for &si in &map.stack_refs {
                // Skip map stack slots at/above the live stack_top — a suspended
                // caller's not-yet-pushed callee result (see above). Never a real
                // root; scanning it reads stale memory → wild-ref SEGV.
                if si >= live_stack_height { continue; }
                let idx = fm.stack_start + si;
                if idx < buf.len() && buf[idx].0 != 0 {
                    if audit && !is_oop(buf[idx].0) {
                        eprintln!("[ROOT_AUDIT] OVER stack#{} val={:#x} in {} pc={} \
                            (map marks it a ref but it is NOT an in-arena oop; \
                            map stack={:?}; map_height={} live_height={})",
                            si, buf[idx].0, fm.name, fm.pc, map.stack_refs,
                            map.stack_height, live_stack_height);
                    }
                    roots.push(&mut buf[idx].0 as *mut u64);
                }
            }
            // DIFFERENTIAL AUDIT: any local/stack slot that holds a valid in-arena
            // oop but is NOT in the precise map's ref set is a MISSED root. Report
            // it with the exact method/bci/slot so the oop-map bug is pinpointed.
            if audit {
                use std::collections::HashSet;
                let local_set: HashSet<usize> = map.local_refs.iter().copied().collect();
                let stack_set: HashSet<usize> = map.stack_refs.iter().copied().collect();
                for li in 0..fm.local_len {
                    let idx = fm.local_start + li;
                    if idx < buf.len() && is_oop(buf[idx].0) && !local_set.contains(&li) {
                        eprintln!("[ROOT_AUDIT] MISSED local#{} oop={:#x} in {} pc={} (map locals={:?})",
                            li, buf[idx].0, fm.name, fm.pc, map.local_refs);
                    }
                }
                let stack_height = fm.stack_top.saturating_sub(fm.stack_start);
                for si in 0..stack_height {
                    let idx = fm.stack_start + si;
                    if idx < buf.len() && is_oop(buf[idx].0) && !stack_set.contains(&si) {
                        eprintln!("[ROOT_AUDIT] MISSED stack#{} oop={:#x} in {} pc={} (map stack={:?}, height={})",
                            si, buf[idx].0, fm.name, fm.pc, map.stack_refs, stack_height);
                    }
                }
            }
        }
        #[cfg(jit)]
        roots.extend(self.compiled_frame_oops().into_iter().filter(|&p| unsafe { *p } != 0));
        // Non-frame roots: exact refs, include verbatim.
        if self.thread_obj.0 != 0 {
            roots.push(&mut self.thread_obj.0 as *mut u64);
        }
        if self.scoped_value_cache.0 != 0 {
            roots.push(&mut self.scoped_value_cache.0 as *mut u64);
        }
        if self.async_exception.0 != 0 {
            roots.push(&mut self.async_exception.0 as *mut u64);
        }
        for v in self.scratch_roots.iter_mut() {
            if *v != 0 { roots.push(v as *mut ju4); }
        }
        // member_name_cache is keyed by a MemberName's raw oop address. A MOVING
        // collector cannot keep an oop-address-keyed side table: rooting the keys
        // (rewriting them in place to the post-move address) corrupts the map
        // (HashMap never rehashes → the entry is misfiled → the next lookup
        // SIGSEGVs in fxhash). HotSpot stores the resolved target IN the MemberName
        // oop (vmtarget), so its "cache" moves with the object — there is no
        // address-keyed table. We mirror the EFFECT by discarding this derived
        // cache at each GC (like HotSpot clearing inline caches at a safepoint): it
        // repopulates lazily, and the MemberName oops stay live via their real
        // owners (MH.form.vmentry), so we neither root nor evacuate the stale keys.
        self.member_name_cache.clear();
        // pending_exception: a heap ref held outside the frame slots — must move
        // with the object or it dangles after evacuation.
        if let Some(ref mut pe) = self.pending_exception {
            if *pe != 0 { roots.push(pe as *mut ju4); }
        }
        roots.extend(self.jni_handles.oops_do());
        // Fast-locked objects (LockStack::oops_do): the lock stack holds their
        // addresses, which must follow the objects when they move.
        for v in self.lock_stack.oops_mut() {
            roots.push(v as *mut ju4);
        }
        // Each frame's implicit monitor object (synchronized method) — a heap ref
        // in the Frame, not the operand stack; evacuate it too.
        for f in self.frames.iter_mut() {
            if f.sync_obj_ref != 0 {
                roots.push(&mut f.sync_obj_ref as *mut ju4);
            }
        }
        roots
    }

    /// DEBUG cross-check (gated on JVMCRAFT_GC_OOPMAP_CHECK=1): for every frame
    /// with a real MethodInfo, compute the PRECISE oop map at `frame.pc` via
    /// GenerateOopMap and verify it against the live frame:
    ///   1. every slot the precise map calls a reference must hold either null
    ///      (0) or a VALID in-arena oop — if it holds a non-oop bit pattern, the
    ///      analysis mislabeled a primitive as a reference (FATAL for a moving GC);
    ///   2. report (non-fatal) any slot the precise map calls a reference that
    ///      the conservative scan would also keep — confirming precise ⊆ live.
    ///
    /// This is the safety gate before a copying collector can trust the maps.
    /// No-op unless the env var is set. Returns (checked_frames, mismatches).
    pub(crate) fn gc_oopmap_crosscheck(&mut self) -> (usize, usize) {
        use crate::runtime::oopmap::cache::StoppedAt;
        if std::env::var("JVMCRAFT_GC_OOPMAP_CHECK").as_deref() != Ok("1") {
            return (0, 0);
        }
        // Stable raw ptr to the GenHeap for is_valid_oop checks; `&self.arena`
        // (the FRAME arena) is borrowed separately below — different arena.
        let fa: *const crate::runtime::heap::HeapSpace = vm!(self, heap).field_arena_box();
        let mut checked = 0usize;
        let mut mismatches = 0usize;
        // Snapshot frame metadata first (immutable borrow), then read arena slots.
        struct FrameMeta { method: *const crate::class_loader::methods::MethodInfo,
                           class: *const crate::class_loader::class_file::ClassFile,
                           pc: usize, local_start: usize, local_len: usize,
                           stack_start: usize, stack_top: usize, is_top: bool, name: String }
        let top_idx = self.frame_at_poll();
        let metas: Vec<FrameMeta> = self.frames.iter().enumerate().map(|(i, f)| FrameMeta {
            method: f.method_ptr(), class: f.class_file_ptr(), pc: f.pc,
            local_start: f.local_start, local_len: f.local_len, stack_start: f.stack_start,
            stack_top: f.stack_top, is_top: Some(i) == top_idx,
            name: format!("{}.{}{}", f.get_classname(), f.get_method_name(), f.get_method_type()),
        }).collect();

        let mut method_less = 0usize;
        for m in &metas {
            if m.method.is_null() || m.class.is_null() {
                // A frame with no Method* has no GenerateOopMap → the copying GC
                // cannot precisely scan it. HotSpot has an oop map for EVERY frame
                // (LambdaForms run as real hidden-class bytecode with real
                // Method*); a method-less frame is a JVMCraft divergence that MUST
                // be eliminated for 1:1. Count them so we can measure/close the gap.
                method_less += 1;
                eprintln!("[OOPMAP_METHODLESS_FRAME] {}", m.name);
                continue;
            }
            let class = unsafe { &*m.class };
            let method = unsafe { &*m.method };
            // The same bci and stack height as collect_frame_roots_precise.
            let at = if m.is_top { StoppedAt::Before(m.pc) } else { StoppedAt::Within(m.pc) };
            let Some(map) = class.mask_for(method, at) else { continue };
            checked += 1;
            let buf = self.arena.buf();
            // Locals the map calls references.
            for &li in &map.local_refs {
                if li >= m.local_len { continue; }
                let v = buf[m.local_start + li].0;
                if v != 0 && !unsafe { (*fa).is_valid_oop(v) } {
                    mismatches += 1;
                    // Classify: in a from-space chunk? klass bits? (distinguishes a
                    // real-oop-wrongly-rejected from a primitive-mislabeled-as-ref.)
                    let aligned = (v as usize).is_multiple_of(std::mem::size_of::<super::types::Slot>());
                    let in_arena = unsafe { (*fa).used_ranges() }.iter()
                        .any(|&(lo, hi)| (v as usize) >= lo && (v as usize) < hi);
                    let klass_bits = if aligned {
                        unsafe { (*(v as *const super::types::Oop)).klass.address() }
                    } else { 0 };
                    eprintln!("[OOPMAP_MISMATCH] {}.{} pc={} local#{} = {:#x} labeled REF but not valid oop \
                        (aligned={} in_arena={} klass={:#x})",
                        class.get_name(), method.get_name(), m.pc, li, v, aligned, in_arena, klass_bits);
                }
            }
            let live_h = if m.is_top { usize::MAX } else { m.stack_top.saturating_sub(m.stack_start) };
            for &si in &map.stack_refs {
                if si >= live_h { continue; }
                let v = buf[m.stack_start + si].0;
                if v != 0 && !unsafe { (*fa).is_valid_oop(v) } {
                    mismatches += 1;
                    eprintln!("[OOPMAP_MISMATCH] {}.{} pc={} stack#{} = {:#x} labeled REF but not a valid oop \
                        (is_top={} live_h={})",
                        class.get_name(), method.get_name(), m.pc, si, v, m.is_top, live_h);
                }
            }
            // (No runtime UNDER-scan here: it flags dead locals that still hold a
            // stale oop, which the STATIC StackMapTable verifier proves our map
            // already ⊇ the verifier's live set at every boundary — so a runtime
            // "our map omits a valid-oop slot" is a dead slot, not a missed live
            // root. The authoritative 1:1 check is the StackMapTable sweep, which
            // is clean. See oopmap::verify.)
        }
        #[cfg(jit)]
        for p in self.compiled_frame_oops() {
            let v = unsafe { *p };
            if v != 0 && !unsafe { (*fa).is_valid_oop(v) } {
                mismatches += 1;
                eprintln!("[OOPMAP_MISMATCH] {:#x} in {} labeled REF but not a valid oop", v, self.vframes().next().expect("a compiled frame"));
            }
        }
        if method_less > 0 {
            eprintln!("[OOPMAP_METHODLESS] {} frame(s) have NO Method* (no precise map) — 1:1 gap to close (hidden-class generation)", method_less);
        }
        (checked, mismatches)
    }

    /// Push a heap ref onto the scratch-root stack so it (and its transitive
    /// closure) survives any GC until popped. Returns the prior stack depth —
    /// pass it to `scratch_restore` to pop everything pushed since. No-op
    /// without `gc`. See `scratch_roots`.
    #[inline]
    pub(crate) fn scratch_push(&mut self, obj_ref: ju4) {
        if obj_ref != 0 { self.scratch_roots.push(obj_ref); }
    }

    /// Current scratch-root depth (a checkpoint to restore to).
    /// Slow path of the polling word's GC_NEEDED bit: disarm, then evaluate
    /// the real condition (clear-then-check — see WorldLock::disarm_gc_needed).
    /// Stress mode keeps the poll armed so every poll collects.
    pub(crate) fn poll_gc_needed(&self) -> bool {
        let heap = vm!(self, heap);
        if heap.gc.stress { return true; }
        vm_direct!(self, world).disarm_gc_needed();
        heap.gc_needed()
    }

    #[inline]
    pub(crate) fn scratch_mark(&self) -> usize { self.scratch_roots.len() }

    /// Pop scratch roots back to a checkpoint from `scratch_mark`.
    #[inline]
    pub(crate) fn scratch_restore(&mut self, mark: usize) {
        if mark <= self.scratch_roots.len() { self.scratch_roots.truncate(mark); }
    }

    /// Current (post-GC) value of the scratch root at `idx`. The collector
    /// evacuates+updates scratch roots in place, so this reflects any relocation
    /// since the ref was pushed — the way to read a moved oop's new address back
    /// into a native Rust local. 0 if out of range.
    #[inline]
    pub(crate) fn scratch_at(&self, idx: usize) -> ju4 {
        self.scratch_roots.get(idx).copied().unwrap_or(0)
    }

    /// Pin a heap ref as a GC root for as long as the returned handle lives, and
    /// read its (always up-to-date) value back through [`GcRoot::get`].
    ///
    /// THE programmatic fix for the "native Rust local holds an obj_ref across a
    /// call that runs Java bytecode (→ a GC that moves the object)" bug class.
    /// A bare `let r: ju4 = alloc()` is a dangling ref waiting to happen: it is
    /// not a GC root, so a collection during a later `call_and_resolve_method*`
    /// moves the object and leaves `r` pointing at freed from-space. Holding the
    /// ref via `GcRoot` instead makes it a scratch root (evacuated + updated in
    /// place by the collector), and `get()` reads the current address — so it is
    /// impossible to observe a stale value. The handle pops its root on Drop
    /// (scope-scoped, like a HotSpot Handle in a HandleMark).
    ///
    /// Usage: `let this = self.gc_root(alloc_obj(..)?); ...call Java...; this.get()`.
    #[inline]
    #[must_use = "the ref is only rooted while the GcRoot handle is alive"]
    pub(crate) fn gc_root(&mut self, obj_ref: ju4) -> GcRoot {
        let idx = self.scratch_roots.len();
        self.scratch_roots.push(obj_ref);
        GcRoot { idx, jt: self as *mut JavaThread }
    }

    /// Open a scratch-root scope (HotSpot HandleMark analogue): records the current
    /// scratch depth and, on Drop, pops every root pushed after it — on ANY exit
    /// path (return, `?`-error, panic). Push roots directly via `scratch_roots`
    /// while the returned guard is alive; they're all released when it drops.
    #[inline]
    #[must_use = "roots pushed in this scope are only pinned while the guard is alive"]
    pub(crate) fn scratch_scope(&mut self) -> ScratchScope {
        ScratchScope { mark: self.scratch_roots.len(), jt: self as *mut JavaThread }
    }

    /// Enter a safepoint-safe region: about to block in native/Rust code that
    /// won't touch the Java frames (Object.wait, Unsafe.park, Reference pending
    /// wait, thread join). Publishes frames as stable so a GC coordinator may
    /// scan them. Mirrors HotSpot's transition to `_thread_in_native`/`blocked`.
    /// `blocked=true` for monitor/park waits, false for plain native.
    #[inline]
    pub(crate) fn transition_to_native(&mut self, blocked: bool) {
        self.may_collect();
        self.sync.set_state(if blocked {
            super::sync::thread_state::BLOCKED
        } else {
            super::sync::thread_state::IN_NATIVE
        });
        // Release HeapAccess so a blocking native never holds up stop_the_world
        // (a thread parked in read()/wait()/park() must be safepoint-safe). The
        // collector walks such a thread's frames via jt_ptr instead.
        self.drop_heap_access();
    }

    /// Leave a safepoint-safe region and resume running Java. If a collection is
    /// in progress we must NOT touch any oop until it finishes — block first
    /// (HotSpot's native→Java `block_if_requested`), THEN flip back to IN_JAVA.
    /// Returning IN_JAVA while a GC is mid-walk of our frames would race the
    /// coordinator's scan.
    #[inline]
    pub(crate) fn transition_from_native(&self) {
        // ORDER MATTERS (1:1 HotSpot ThreadStateTransition native→Java): acquire
        // HeapAccess FIRST (blocks until any in-progress StoppedWorld ends), THEN
        // flip to IN_JAVA. The reverse (flip then acquire) leaves a window where
        // the thread is IN_JAVA but holds no HeapAccess: a coordinator that just
        // took the write guard would then walk the heap with this thread flagged
        // IN_JAVA (GC_PREWALK_LIVE) — and if it resumes into bytecode in that
        // window it races the evacuation. Acquiring first makes "IN_JAVA" imply
        // "holds HeapAccess", so stop_the_world (which waits for all read guards
        // to drop) provably excludes every IN_JAVA thread from the walk.
        self.acquire_heap_access();
        self.sync.set_state(super::sync::thread_state::IN_JAVA);
    }

    /// Run a potentially-BLOCKING operation (a libc syscall — read/recv/accept/
    /// poll/kevent/connect/wait/park, etc.) with the thread marked safepoint-safe
    /// for its whole duration, restoring IN_JAVA when it returns. This is the
    /// SINGLE choke point for blocking native calls: it makes the
    /// transition_to_native / transition_from_native pair balanced-by-
    /// construction (no forgotten/unbalanced transition, no early-return leak),
    /// matching HotSpot's discipline that every blocking OS call goes through a
    /// transition-aware wrapper (ThreadBlockInVM / os::read). Every blocking
    /// syscall goes through here, which `test_blocking_calls` checks. `errno` is that
    /// of the call.
    ///
    /// `blocked=true` (BLOCKED state) for indefinite waits (console read, monitor,
    /// park); `false` (IN_NATIVE) for bounded native work. The closure must NOT
    /// touch Java frames/oops (we're safepoint-safe; a GC may be walking them).
    #[inline]
    pub(crate) fn blocking_native<T>(&mut self, blocked: bool, f: impl FnOnce() -> T) -> T {
        self.transition_to_native(blocked);
        let r = f();
        let errno = crate::utils::errno();
        self.transition_from_native();
        crate::utils::set_errno(errno);
        r
    }


    /// Acquire this thread's `HeapAccess` token (runtime::safepoint): "I am
    /// running Java." Idempotent — no-op if already held. Called when a thread
    /// starts running bytecode and when it resumes from a blocking native. While
    /// held, a collector's `stop_the_world()` blocks; the thread must reach a
    /// poll (which drops it) before a collection can proceed.
    #[inline]
    pub(crate) fn acquire_heap_access(&self) {
        let cur = self.heap_access.take();
        if cur.is_none() {
            let world = std::sync::Arc::clone(&self.vm.world);
            self.heap_access.set(Some(world.acquire()));
        } else {
            self.heap_access.set(cur);
        }
    }

    fn has_heap_access(&self) -> bool {
        let access = self.heap_access.take();
        let has = access.is_some();
        self.heap_access.set(access);
        has
    }

    /// Release this thread's `HeapAccess` (becoming safepoint-safe) for the
    /// duration of a blocking native / while parked. The collector may run while
    /// released. No-op if not currently held. `&self` via Cell — only this
    /// owning thread ever touches its own heap_access.
    #[inline]
    pub(crate) fn drop_heap_access(&self) {
        drop(self.heap_access.take());
    }

    /// The slow path of a poll in compiled code.
    #[cfg(jit)]
    pub(crate) fn safepoint_in_compiled_code(&mut self) {
        if vm_direct!(self, world).is_gc_pending() {
            self.safepoint_park();
        } else if vm!(self, heap).gc.stress_compiled || self.poll_gc_needed() {
            self.do_gc_stw(Collection::Young);
        }
    }

    /// Park at a safepoint — called from a poll when a collection is pending.
    /// Releases this thread's `HeapAccess` (unblocking `stop_the_world`) and
    /// blocks re-acquiring it until the collection finishes. The coordinator
    /// scans our frames itself, so it does not matter how many collections run
    /// before we are scheduled again.
    fn safepoint_park(&mut self) {
        // Loop: another collection may be pending by the time we resume.
        loop {
            if !vm_direct!(self, world).is_gc_pending() {
                // No collection pending — ensure we hold access and resume.
                self.acquire_heap_access();
                break;
            }
            // Our frames and TLAB must be visible to the coordinator.
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            // Informational: the WorldLock, not this flag, gates the collector.
            self.sync.set_state(super::sync::thread_state::PARKED);
            // Drop HeapAccess → collector's write_arc can proceed. Re-acquire →
            // blocks until the collector releases StoppedWorld (collection done).
            self.drop_heap_access();
            self.acquire_heap_access();
            // NOTE: our TLAB was reset to empty by the coordinator's
            // reset_all_tlabs (over the registry) during this collection — a TLAB
            // must not survive a collection pointing into the evacuated from-space.
            // So no per-thread reset is needed here; the first post-GC allocation
            // refills from the new arena.
            self.sync.set_state(super::sync::thread_state::IN_JAVA);
        }
    }

    /// Deliver an installed async exception (HotSpot
    /// `JavaThread::handle_async_exception`, run when the target processes the
    /// handshake at a safepoint poll): move it to `pending_exception` so the
    /// poll site unwinds from the current bci. Returns true if one was thrown.
    #[inline]
    pub(crate) fn take_async_exception(&mut self) -> bool {
        if self.async_exception.0 == 0 || self.pending_exception.is_some() {
            return false;
        }
        self.pending_exception = Some(self.async_exception.as_ref());
        self.async_exception = types::Slot::NONE;
        true
    }

    /// HotSpot `is_in_scoped_access` (scopedMemoryAccess.cpp): walk at most 10
    /// frames from the top; at the FIRST frame whose method is @Scoped, report
    /// whether any of its reference-typed locals (precise oop map at the frame's
    /// bci — HotSpot's StackValue T_OBJECT) is `session`. Only that first
    /// @Scoped frame is examined. Requires the world stopped (frames stable).
    fn is_in_scoped_access(&self, session: ju4) -> bool {
        use crate::runtime::vframe::VFrame;
        const MAX_CRITICAL_STACK_DEPTH: usize = 10;
        let buf = self.arena.buf();
        for vframe in self.java_vframes().take(MAX_CRITICAL_STACK_DEPTH) {
            let Some(method) = vframe.method().filter(|m| m.is_scoped()) else { continue };
            // classFileParser honours @Scoped only for privileged (boot /
            // platform loader = named JDK module) classes.
            let pkg = vframe.class_name().rsplit_once('/').map(|(p, _)| p).unwrap_or("");
            if vm!(self, class_loader).modulemanager.boot_package_location(pkg).is_none() {
                continue;
            }
            return match vframe {
                // SAFETY: the class of a frame stays.
                VFrame::Interpreted(f) => unsafe { &*f.class_file_ptr() }.mask_for(method, self.stopped_at(f)).is_some_and(|m| m.local_refs.iter().any(|&li| {
                    let idx = f.local_start + li;
                    idx < buf.len() && buf[idx].0 == session
                })),
                #[cfg(jit)]
                VFrame::Compiled { frame, depth, .. } => frame.local_references(depth).contains(&session),
                VFrame::Native(_) => false,
            };
        }
        false
    }

    /// Run a VM operation with all other threads stopped (VMThread::execute), waiting
    /// out one that is in progress, so a collection may come before it.
    pub(crate) fn at_safepoint<T>(&mut self, operation: impl FnOnce(&mut Self) -> T) -> T {
        use std::sync::atomic::Ordering;
        self.claim_safepoint();
        let world = std::sync::Arc::clone(&self.vm.world);
        self.drop_heap_access();
        let stopped = world.stop_the_world();
        std::sync::atomic::fence(Ordering::SeqCst);
        let result = operation(self);
        std::sync::atomic::fence(Ordering::SeqCst);
        drop(stopped);
        vm_direct!(self, safepoint).gc_in_progress.store(false, Ordering::Release);
        self.acquire_heap_access();
        result
    }

    /// ScopedMemoryAccess.closeScope0 — HotSpot `ScopedMemoryAccess_closeScope`:
    /// `Handshake::execute(CloseScopedMemoryClosure)` over every JavaThread.
    /// Each thread found inside a @Scoped access to `session` gets `error`
    /// installed as an async exception (unless one is already pending), which
    /// it throws at its next poll — unwinding it out of the access before the
    /// session's memory is released.
    ///
    /// The handshake is run as a VM operation under the same single-coordinator
    /// stop-the-world as a collection (claim → stop_the_world → work → resume),
    /// so every other thread is either parked at a poll or blocked in native,
    /// and its frames are stable to walk.
    pub(crate) fn close_scope_handshake(&mut self, session: ju4, error: ju4) {
        // Root both across any collection we may have to wait out below.
        let session_root = self.gc_root(session);
        let error_root = self.gc_root(error);
        self.at_safepoint(|jvm| {
            // No collection runs now: refs are stable.
            let session = session_root.get();
            let error = error_root.get();
            // SAFETY of both: no thread runs Java code now.
            #[cfg(jit)]
            unsafe { jvm.deoptimize_last_frame(); }
            if jvm.async_exception.0 == 0 && jvm.is_in_scoped_access(session) {
                jvm.async_exception = types::Slot::obj_ref(error);
            }
            vm_direct!(jvm, thread_registry).for_each_other_thread(jvm.vm_id, |jt| {
                #[cfg(jit)]
                unsafe { jt.deoptimize_last_frame(); }
                if jt.async_exception.0 == 0 && jt.is_in_scoped_access(session) {
                    jt.async_exception = types::Slot::obj_ref(error);
                }
            });
        });
        drop(error_root);
        drop(session_root);
    }

    /// Heap capacity check for an allocating bytecode that is about to take
    /// `bytes` — HotSpot's allocation slow path (`MemAllocator::allocate` →
    /// `mem_allocate` → `VM_CollectForAllocation` → retry → OutOfMemoryError).
    /// If the allocation fits under -Xmx, returns true. Otherwise it collects
    /// (or waits out a collection another thread already started) and retries;
    /// if it STILL doesn't fit, it sets a pending
    /// `java.lang.OutOfMemoryError: Java heap space` and returns false — the
    /// caller must then allocate nothing and push nothing.
    ///
    /// GC-SAFETY: callable only from new/newarray/anewarray/multianewarray
    /// BEFORE they pop any operand or hold any oop in a Rust local: the operand
    /// stack is then in the bytecode's entry state, which is exactly what the
    /// precise oop map at the opcode bci describes (the same state the
    /// allocation-boundary poll in the dispatch loop collects at). `frame.pc`
    /// is temporarily rewound to the opcode bci (`last_opcode_pc`) because the
    /// oop map keys on it; the operand bci the exec_* reader advanced to is
    /// restored afterwards.
    pub(crate) fn ensure_heap_capacity(&mut self, bytes: usize) -> bool {
        // In compiled code the interpreter's top frame waits for a call instead.
        #[cfg(jit)]
        if self.is_in_compiled_code() { return self.ensure_heap_capacity_in_call(bytes); }
        self.make_heap_capacity(bytes, true)
    }

    /// `ensure_heap_capacity` for a native or for compiled code: the interpreter's top frame
    /// is in the middle of a call, whose arguments aren't on its stack any more.
    pub(crate) fn ensure_heap_capacity_in_call(&mut self, bytes: usize) -> bool {
        self.make_heap_capacity(bytes, false)
    }

    fn make_heap_capacity(&mut self, bytes: usize, is_at_poll: bool) -> bool {
        let max = vm!(self, heap).max_heap_bytes();
        let fits = |jvm: &Self| {
            vm!(jvm, heap).used_heap_bytes().saturating_add(bytes) <= max
        };
        if fits(self) { return true; }
        // VM init can't throw (HotSpot instead refuses to start with a heap
        // too small to bootstrap); before bootstrap_complete do_gc_stw is a
        // no-op too, so just allocate.
        if !vm!(self, bootstrap_complete).load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        let Some(f) = self.frames.last_mut() else { return true };
        let saved_pc = f.pc;
        if is_at_poll { f.pc = f.last_opcode_pc; }
        let collect = |thread: &mut Self, what: Collection| {
            if is_at_poll { thread.at_poll(|thread| thread.do_gc_stw(what)) } else { thread.do_gc_stw(what) }
        };
        // HotSpot SerialHeap::satisfy_failed_allocation: a young collection, then
        // a full one, and as the last resort one that clears the soft references.
        // Another thread's collection may be the one that ran, hence the loops on
        // the counts.
        collect(self, Collection::Young);
        if !fits(self) {
            let full_count = vm!(self, heap).gc.full_count;
            while vm!(self, heap).gc.full_count == full_count { collect(self, Collection::Full); }
        }
        if !fits(self) {
            let clear_count = vm!(self, heap).gc.clear_count;
            while vm!(self, heap).gc.clear_count == clear_count { collect(self, Collection::FullClearingSoftReferences); }
        }
        if let Some(f) = self.frames.last_mut() { f.pc = saved_pc; }
        if fits(self) { return true; }
        self.pending_exception = Some(self.out_of_memory_error(super::heap::OutOfMemory::JavaHeap));
        false
    }

    /// HotSpot `Universe::out_of_memory_error_java_heap` /
    /// `gen_out_of_memory_error`: while preallocated errors remain (4 by
    /// default), each throw gets its own OOME with a filled-in stack trace;
    /// after that the shared default error — no stack trace — is thrown.
    fn out_of_memory_error(&mut self, kind: super::heap::OutOfMemory) -> ju4 {
        use std::sync::atomic::Ordering;
        let took = vm!(self, heap).oome_prealloc_avail
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| if n > 0 { Some(n - 1) } else { None })
            .is_ok();
        if took {
            return self.alloc_exception_msg("java/lang/OutOfMemoryError", kind.message()).0;
        }
        match vm!(self, heap).oome_default(vm_mut!(self, class_loader), kind) {
            Ok(r) => r,
            Err(e) => self.report_to_exception(&e).0,
        }
    }

    /// Klass::check_array_allocation_length. False: the exception is pending.
    pub(crate) fn check_array_allocation_length(&mut self, length: i32) -> bool {
        if types::is_array_length(length) { return true; }
        self.pending_exception = Some(if length < 0 {
            self.alloc_exception_msg("java/lang/NegativeArraySizeException", &length.to_string()).0
        } else {
            self.out_of_memory_error(super::heap::OutOfMemory::ArraySize)
        });
        false
    }

    /// The same for all arrays of a new multi-dimensional one, the outermost first
    /// (ObjArrayKlass::multi_allocate). Below an empty array there are none, but a
    /// negative length is an error there too.
    pub(crate) fn check_multiarray_lengths(&mut self, lengths: impl Iterator<Item = i32>) -> bool {
        let mut empty = false;
        for n in lengths {
            if (!empty || n < 0) && !self.check_array_allocation_length(n) { return false; }
            empty |= n == 0;
        }
        true
    }

    /// The int operand `depth` slots below the top of the current frame's
    /// operand stack, without popping (array counts/dimensions, read before
    /// ensure_heap_capacity so the stack stays in bytecode-entry state).
    fn peek_int_operand(&self, depth: usize) -> Option<i32> {
        let f = self.frames.last()?;
        let idx = f.stack_top.checked_sub(1 + depth)?;
        if idx < f.stack_start { return None; }
        Some(self.arena.buf()[idx].as_int())
    }

    /// What an object of `size` slots takes.
    pub(crate) fn bytes_of_slots(size: usize) -> usize { size.saturating_mul(std::mem::size_of::<types::Slot>()) }

    /// Stop-the-world GC: request all mutators to park, collect their roots,
    /// collect what is asked for, then resume. Matches HotSpot's VM_Operation::doit() for
    /// GC — the triggering thread acts as the GC coordinator.
    pub(crate) fn do_gc_stw(&mut self, what: Collection) {
        if !vm!(self, bootstrap_complete).load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }

        let self_tid = self.vm_id;

        // SINGLE COORDINATOR: only one thread runs the collection. If we lose the
        // claim, another thread is (about to be) the coordinator — it will set
        // gc_pending, so we just park as a mutator until the collection finishes
        // (drop access, wait for gc_pending to clear), then return. Without this,
        // two threads would both stop_the_world() → the second re-evacuates after
        // the first, with stale roots, and they serialize on write_arc (stall).
        if !vm_direct!(self, safepoint).try_start_gc() {
            // gc_in_progress is set synchronously by the winner's try_start_gc
            // (before it stops the world), so waiting on it has no claim→stop gap.
            self.sync.set_state(super::sync::thread_state::PARKED);
            self.drop_heap_access();
            while vm_direct!(self, safepoint).gc_in_progress.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::yield_now();
            }
            self.acquire_heap_access();
            self.sync.set_state(super::sync::thread_state::IN_JAVA);
            return;
        }

        // ── STOP THE WORLD via the type-enforced WorldLock (runtime::safepoint) ──
        // Drop OUR OWN HeapAccess first (else stop_the_world's exclusive guard can
        // never be granted — we'd wait on our own read guard). Then acquire
        // StoppedWorld: it sets gc_pending (mutators park at their next poll,
        // dropping their HeapAccess) and blocks until EVERY
        // HeapAccess is dropped. On return, no thread can touch the heap — a
        // compile-time-enforced stop-the-world. This replaces the old
        // requested/arm/wait/resume atomic handshake entirely.
        //
        self.retire_tlab_tail();
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let world = std::sync::Arc::clone(&self.vm.world);
        self.drop_heap_access();
        let stopped = world.stop_the_world();

        // Full fence: pairs with the mutator-side fence; all parked threads' TLAB
        // writes (object headers, fillers) visible before we walk the heap.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);

        // Roots: our own frames here, every other thread's from the registry
        // below (HotSpot Threads::oops_do, run by the VM thread).
        // BADROOT SOURCE TAGGING (JVMCRAFT_GC_ROOT_AUDIT=1): validate roots after
        // each source so a garbage (non-oop) root is attributed to the collector
        // that produced it. Reads klass addrs + arena ranges once. Cheap check:
        // slot-aligned + in a from-space chunk + known klass. Off by default.
        let audit_src = std::env::var("JVMCRAFT_GC_ROOT_AUDIT").as_deref() == Ok("1");
        let (aud_ranges, aud_klasses) = if audit_src {
            let r = vm!(self, heap).field_arena_box().used_ranges();
            let k = if !vm!(self, heap).loader_ptr().is_null() {
                unsafe { &*vm!(self, heap).loader_ptr() }.collect_klass_addrs()
            } else { Default::default() };
            (r, k)
        } else { (Vec::new(), Default::default()) };
        let check_src = |roots: &[*mut ju4], from: usize, label: &str| {
            if !audit_src { return; }
            for &r in &roots[from..] {
                let v = unsafe { *r };
                if v == 0 { continue; }
                let aligned = (v as usize).is_multiple_of(std::mem::size_of::<types::Slot>());
                let in_arena = aligned && match aud_ranges.binary_search_by_key(&(v as usize), |&(lo,_)| lo) {
                    Ok(_) => true, Err(0) => false,
                    Err(i) => { let (lo,hi)=aud_ranges[i-1]; (v as usize)>=lo && (v as usize)<hi }
                };
                let known = in_arena && aud_klasses.contains(&unsafe { (*(v as *const types::Oop)).klass }.address());
                if !aligned || !in_arena || !known {
                    eprintln!("[ROOT_SRC] {} slot {:p} = {:#x} BAD (aligned={} in_arena={} known_klass={})",
                        label, r, v, aligned, in_arena, known);
                }
            }
        };
        let mut roots = self.collect_frame_roots();
        check_src(&roots, 0, "own frames");
        let m0 = roots.len();
        #[cfg(jit)]
        if let Some(broker) = vm!(self, compile_broker) { broker.oops_do(&mut roots); }
        check_src(&roots, m0, "compiled code");
        // NOTE: the boot loader's unnamed Module oop is no longer rooted here.
        // It now lives in the heap's `VmGlobal` OopStorage (D1) and is rooted
        // wholesale by `collect_heap_roots` → `OopStorageSet::strong_oops_do`.
        // SharedJVM.boot_loader_unnamed_module now
        // holds only the stable storage SLOT ID, not the oop — so there is no
        // bare-oop field left to hand-scan (the D0 gap is designed out).
        let m1 = roots.len();
        vm_direct!(self, thread_registry).collect_gc_roots(&mut roots, self_tid);
        check_src(&roots, m1, "thread_registry");
        // INVARIANT PROBE: no other registered thread may be IN_JAVA now.
        if vm!(self, heap).gc.verify_before {
            let still = vm_direct!(self, thread_registry).running_java_tids_excluding(self_tid);
            if !still.is_empty() {
                eprintln!("[GC_PREWALK_LIVE] {} thread(s) still IN_JAVA at walk: {:?}\n{}",
                    still.len(), still,
                    vm_direct!(self, thread_registry).debug_thread_states(self_tid));
            }
        }
        // OOPMAP cross-check (JVMCRAFT_GC_OOPMAP_CHECK=1): validate the precise
        // GenerateOopMap against this coordinator's own live frames before the
        // walk. The safety gate for the future copying collector. No-op unless the env var is set.
        {
            let (mut checked, mut mismatches) = self.gc_oopmap_crosscheck();
            let (oc, om) = vm_direct!(self, thread_registry).oopmap_crosscheck_all(self_tid);
            checked += oc; mismatches += om;
            if checked > 0 || mismatches > 0 {
                eprintln!("[OOPMAP_CHECK] GC #{}: {} frame(s) checked (all threads), {} mismatch(es)",
                    vm!(self, heap).gc.gc_count, checked, mismatches);
            }
        }
        // Snapshot the ObjectMonitor table's keys (raw oop addresses) so the
        // copying collector can report which of them moved — those entries must be
        // rekeyed to the post-move address, or a thread that owns a monitor whose
        // object is evacuated would, on its next monitorenter/exit, look up the new
        // address, miss, and get a fresh unowned monitor (losing its lock → the
        // gc_while_waiting deadlock).
        let monitor_keys = vm_direct!(self, monitor_table).snapshot_keys();
        // NOTE: the ModuleManager no longer needs old→new module-oop moves reported
        // here. Part C re-keyed all its tables by module NAME (1:1 with HotSpot's
        // ModuleEntryTable keyed by Symbol); the only module oop it holds is each
        // Module.obj_ref, which IS rooted (collect_gc_roots) and updated in place.
        // So there is nothing to rehash — the "module not found <addr>" class is
        // designed out, not patched. See modulemanager.rs.
        // Every slot of every frame, live or not, for the missed-root check: see
        // Heap::collect.
        let mut conservative = Vec::new();
        if vm!(self, heap).verify_no_stale_roots {
            conservative = self.collect_frame_roots_conservative();
            conservative.extend(
                vm_direct!(self, thread_registry).collect_conservative_frame_roots(self_tid));
        }
        let mut missed: Vec<(*mut ju4, ju4, ju4)> = Vec::new();
        let what = if what == Collection::Young && vm!(self, heap).gc.stress_full { Collection::Full } else { what };
        let moved = vm!(self, heap).collect(what, &mut roots, &monitor_keys, &conservative, &mut missed);
        // MISSED-ROOT DETECTOR (JVMCRAFT_STW_MISSED_ROOT_CHECK=1): frame slots
        // naming a live object that the precise oop maps did not mark.
        if !missed.is_empty() {
            let report = self.describe_missed_root_slots(&missed);
            panic!("[STW_MISSED_ROOT] the PRECISE GenerateOopMap failed to mark \
                {} live root(s). Fix the oop map at the named bci(s):\n{}", missed.len(), report);
        }
        if !moved.is_empty() {
            vm_direct!(self, monitor_table).rekey_after_gc(&moved);
            // (ModuleManager no longer needs rehashing here — Part C re-keyed it by
            // module name, so it holds no movable-oop keys; the only module oop,
            // Module.obj_ref, is a rooted value updated in place.)
        }

        // NOTE: the thread registry no longer needs rehashing. It is keyed by the
        // move-stable vm_id (not the Thread-mirror oop), so a copying GC never
        // shifts a key. Each entry's Thread-mirror oop is a rooted VALUE
        // (ThreadEntry.thread_obj), updated in place by collect_gc_roots above —
        // this is what fixed the reuse root-set bug (a daemon-coordinated STW
        // skipped the main thread whose mirror-oop key had moved).

        // Re-initialize EVERY thread's TLAB (1:1 HotSpot ensure_parsability): the
        // collection just evacuated the live set into a fresh arena, so each
        // thread's TLAB (top/end/start) still points into the now-dead from-space.
        // Reset them all to empty WHILE the world is stopped so no thread resumes
        // and bump-allocates / retires through a stale top into reclaimed memory
        // (SIGBUS under mprotect; silent live-object stomp under reuse — this was
        // the reuse `?`/stream survivor). Covers threads parked at a poll AND
        // blocked IN_NATIVE. The coordinator resets its own TLAB below.
        vm_direct!(self, thread_registry).reset_all_tlabs(self_tid);

        // VM_GC_Operation::doit_epilogue: wake the ReferenceHandler.
        if vm!(self, heap).has_pending_references() { vm!(self, heap).pending_references.set_pending(true); }

        // Release StoppedWorld: parked mutators (blocked re-acquiring HeapAccess)
        // and safepoint-safe threads (in transition_from_native) now resume. The
        // Drop impl clears gc_pending first, then releases the write guard.
        drop(stopped);
        // Release the single-coordinator claim so a future GC (and any loser
        // parked waiting on gc_in_progress) proceeds. AFTER dropping StoppedWorld
        // so losers don't resume into bytecode while gc_pending is momentarily
        // still set.
        vm_direct!(self, safepoint).gc_in_progress.store(false, std::sync::atomic::Ordering::Release);
        // Invalidate our TLAB: the collection just evacuated the live set into a
        // FRESH to-space and swapped it in as the arena, so our old TLAB
        // (top/end/start) still points into the now-dead from-space (freed under
        // FREE, recycled under REUSE, guard-paged under MPROTECT). A TLAB must
        // NEVER survive a collection pointing into evacuated space — the next
        // retire_tlab_tail filler-write or bump-alloc through the stale top would
        // stomp reclaimed memory (SIGBUS under mprotect; silent live-object
        // corruption under reuse — the reuse `?`/stream survivor). Reset to empty
        // so the first post-GC allocation refills from the new arena. 1:1 with
        // HotSpot CollectedHeap::ensure_parsability re-initializing TLABs after a
        // collection (a TLAB is retired at GC start and never carried across).
        { self.tlab = super::arena::Tlab::empty(); }
        // Coordinator resumes running Java: re-acquire our own HeapAccess.
        self.acquire_heap_access();
    }
}

/// A spawned thread's JavaThread, pinned in a Box from creation (HotSpot
/// JavaThreads never move) so its address can be published in the thread
/// registry at registration time. Dropping it leaves the registry first, so no
/// GC coordinator can ever reach the freed struct through a stale jt_ptr —
/// whichever path frees it (normal exit, shutdown early-return, a deferred
/// spawn that never ran, or a start0 error).
pub(crate) struct RegisteredThread(Box<JavaThread>);

impl RegisteredThread {
    pub(crate) fn new(jt: JavaThread) -> Self { RegisteredThread(Box::new(jt)) }
    pub(crate) fn addr(&self) -> usize { &*self.0 as *const JavaThread as usize }
    /// Stays registered. For `from_raw`.
    pub(crate) fn into_raw(self) -> *mut JavaThread { &raw mut *std::mem::ManuallyDrop::new(self).0 }
    /// # Safety
    /// From `into_raw`, once.
    pub(crate) unsafe fn from_raw(thread: *mut JavaThread) -> Self { RegisteredThread(unsafe { Box::from_raw(thread) }) }
}

impl std::ops::Deref for RegisteredThread {
    type Target = JavaThread;
    fn deref(&self) -> &JavaThread { &self.0 }
}

impl std::ops::DerefMut for RegisteredThread {
    fn deref_mut(&mut self) -> &mut JavaThread { &mut self.0 }
}

impl Drop for RegisteredThread {
    fn drop(&mut self) {
        let vm_id = self.0.vm_id;
        vm_direct!(self.0, thread_registry).unregister(vm_id);
    }
}

/// Public entry point / orchestrator. Owns shared state (via Arc) and main thread.
#[derive(Debug)]
#[allow(clippy::upper_case_acronyms)]
pub struct JVM {
    pub(crate) shared: Arc<super::sync::VmState>,
    /// Boxed so the main JavaThread has ONE address for its whole life (HotSpot
    /// JavaThreads never move). The thread registry holds this address (jt_ptr,
    /// published at native transitions — possibly during bootstrap, before the
    /// JVM value is returned/moved). The GC coordinator resets TLABs and scans
    /// frames through it; were the struct inline, moving the JVM would leave a
    /// stale jt_ptr — the reset would hit dead memory while the real TLAB kept
    /// pointing into the unmapped from-space.
    pub(crate) main_thread: Box<JavaThread>,
}

impl Drop for JVM {
    fn drop(&mut self) {
        // Signal shutdown + unpark all parkers, THEN wait (bounded) for the daemon
        // threads to actually exit before this JVM's Drop returns.
        //
        // Why the join matters (the multi-JVM-per-process test crash): a daemon
        // (Reference handler / Common-Cleaner) that is still finishing a GC or an
        // allocation when its JVM is dropped keeps running — it holds Arc<VmState>,
        // so the heap stays mapped — and then races the NEXT test's fresh JVM,
        // touching now-stale/rekeyed collector state → a teardown SIGSEGV. Joining
        // here makes each test's daemons quiescent before the next test starts.
        //
        // Bounded, not unconditional: a genuinely-stuck daemon (busy-loop that
        // never observes shutdown) must NOT hang every subsequent test, so we wait
        // only up to a deadline. Well-behaved daemons observe the shutdown flag +
        // unpark within a few ms; the deadline only trips on a real hang.
        self.shared.thread_registry.shutdown_all();
        // The ReferenceHandler, and those in Object.wait, like the Finalizer.
        vm!(self.main_thread, heap).pending_references.wake_all();
        self.shared.monitor_table.notify_all_monitors();
        // Be safepoint-safe while joining, so a daemon-coordinated GC doesn't
        // wait on a main thread that will never poll again.
        self.main_thread.transition_to_native(true);
        self.shared.thread_registry.join_all_timeout(std::time::Duration::from_secs(2));
        // HotSpot JavaThread::exit → Threads::remove: leave the Threads list
        // before the thread's memory is freed. The main JavaThread (and its frame
        // arena) is dropped right after this; a daemon that outlived the join
        // must not reach it through the registry (reset_all_tlabs / root scans
        // would write freed memory). Re-acquire HeapAccess first — that blocks
        // until any in-flight collection is done, and while we hold it no new
        // collection can stop the world — then retire the TLAB and unregister.
        {
            self.main_thread.transition_from_native();
            self.main_thread.retire_tlab_tail();
            let vm_id = self.main_thread.vm_id;
            self.shared.thread_registry.unregister(vm_id);
            self.main_thread.drop_heap_access();
        }
    }
}

impl std::ops::Deref for JVM {
    type Target = JavaThread;
    fn deref(&self) -> &JavaThread {
        &self.main_thread
    }
}

impl std::ops::DerefMut for JVM {
    fn deref_mut(&mut self) -> &mut JavaThread {
        &mut self.main_thread
    }
}

impl JVM {
    #[cfg(feature = "progress-logging")]
    fn parse_trace_filter() -> Vec<String> {
        std::env::var("JVMCRAFT_TRACE")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn make_shared(classes: ClassLoader) -> SharedJVM {
        SharedJVM {
            heap: heap::Heap::new(),
            class_loader: classes,
            nativememory: NativeMemory::new(),
            nativelibs: super::nativelibs::NativeLibManager::new(),
            erroneous_classes: dashmap::DashSet::new(),
            class_path: std::sync::OnceLock::new(),
            // ThreadIdentifier. The class library has chosen that of the main thread:
            // `create_main_thread` goes on behind it.
            next_thread_id: std::sync::atomic::AtomicI64::new(1),
            boot_loader_unnamed_module: None,
            main_thread_group: std::sync::OnceLock::new(),
            memory_beans: std::sync::OnceLock::new(),
            logging_handle: None,
            #[cfg(feature = "progress-logging")]
            trace_filter: Self::parse_trace_filter(),
            #[cfg(jit)]
            compile_broker: None,
            bootstrap_complete: std::sync::atomic::AtomicBool::new(false),
            deferred_threads: Vec::new(),
            threads_enabled: std::sync::atomic::AtomicBool::new(
                std::env::var("JVMCRAFT_THREADS").as_deref() != Ok("0"),
            ),
        }
    }

    fn make_vm(classes: ClassLoader) -> Arc<super::sync::VmState> {
        // Before the heap, so that WebAssembly has them below it: browsers only take an address
        // of less than 2 GB as a part of an instruction.
        crate::class_loader::class_space::initialize();
        let world = super::safepoint::WorldLock::new();
        Arc::new(super::sync::VmState::new(world, Self::make_shared(classes)))
    }

    fn make_jvm(vm_state: Arc<super::sync::VmState>) -> JVM {
        let main_thread = JavaThread::new(&vm_state, super::arena::FrameArena::new());
        JVM { shared: vm_state, main_thread: Box::new(main_thread) }
    }

    #[allow(dead_code)]
    pub(crate) fn mock(user_dir: &str, class_names: Vec<String>, bootstrap: bool) -> Result<JVM> {
        Self::mock_with(user_dir, class_names, bootstrap, true)
    }

    /// Like `mock`, but threads_enabled controls whether Thread.start0 spawns
    /// real OS threads. Set to false for tests that don't need daemons —
    /// avoids accumulating thousands of background threads across the suite.
    #[cfg(test)]
    pub(crate) fn mock_no_threads(
        user_dir: &str,
        class_names: Vec<String>,
        bootstrap: bool,
    ) -> Result<JVM> {
        Self::mock_with(user_dir, class_names, bootstrap, false)
    }

    fn mock_with(
        user_dir: &str,
        class_names: Vec<String>,
        bootstrap: bool,
        threads_enabled: bool,
    ) -> Result<JVM> {
        let mut classes = ClassLoader::new();
        for class_name in class_names {
            classes.add(class_name)?;
        }
        let vm_state = Self::make_vm(classes);
        let mut jvm = Self::make_jvm(vm_state);
        // Wire loader ptr + populate primitive array klass table before any alloc.
        vm!(jvm, heap).set_loader_ptr(vm!(jvm, class_loader));
        vm!(jvm, heap).init_prim_array_klasses(vm!(jvm, class_loader));
        // Per-JVM flag must be set BEFORE bootstrap (daemons spawn during boot).
        jvm.set_threads_enabled(threads_enabled);

        if bootstrap {
            jvm.bootstrap(user_dir)?;
        } else {
            jvm.bootstrap_mock(user_dir)?;
        }
        #[cfg(jit)]
        if crate::compiler::options::is_enabled() { jvm.start_compiler()?; }

        Ok(jvm)
    }

    pub fn build(user_dir: &str, class_names: Vec<String>) -> Result<JVM> {
        let mut classes = ClassLoader::new();
        for class_name in class_names {
            classes.add(class_name)?;
        }
        let vm_state = Self::make_vm(classes);
        let mut jvm = Self::make_jvm(vm_state);
        // Wire loader ptr + populate primitive array klass table before any alloc.
        vm!(jvm, heap).set_loader_ptr(vm!(jvm, class_loader));
        vm!(jvm, heap).init_prim_array_klasses(vm!(jvm, class_loader));

        jvm.bootstrap(user_dir)?;

        Ok(jvm)
    }

    /// Compile hot methods from now on. Dispatch loops that run already go on
    /// without it.
    #[cfg(jit)]
    pub(crate) fn start_compiler(&mut self) -> Result<()> {
        self.start_compilers([Box::new(crate::compiler::c1::C1), Box::new(crate::compiler::c2::C2)])
    }
    #[cfg(jit)]
    pub(crate) fn start_compilers(&mut self, compilers: [Box<dyn crate::compiler::Compiler>; 2]) -> Result<()> {
        // The code of an earlier one would go away with it.
        assert!(vm!(self, compile_broker).is_none(), "there is a compiler already");
        let ci = crate::compiler::ci::Ci::new(vm!(self, class_loader), vm!(self, erroneous_classes), std::sync::Arc::clone(&self.vm.world));
        let stress = vm!(self, heap).gc.stress_compiled;
        // All polls of compiled code go to the VM then.
        #[cfg(target_arch = "x86_64")]
        if stress { vm_direct!(self, world).poll().page().stay_protected(); }
        vm_mut!(self, heap).has_compiler = true;
        *vm_mut!(self, compile_broker) = Some(crate::compiler::broker::CompileBroker::new(compilers, ci, !stress)?);
        Ok(())
    }

    pub fn set_threads_enabled(&mut self, enabled: bool) {
        vm!(self, threads_enabled).store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    #[allow(dead_code)]
    pub fn run(&mut self) -> Result<()> {
        self.main_thread.run_dispatch()
    }

    pub fn run_dispatch(&mut self) -> Result<()> {
        self.main_thread.run_dispatch()
    }

}

impl JavaThread {
    #[inline(always)]
    pub(crate) fn has_pending(&self) -> bool {
        self.pending_exception.is_some()
    }

    #[inline(always)]
    pub(crate) fn take_pending(&mut self) -> Option<ju4> {
        self.pending_exception.take()
    }

    pub(crate) fn set_logging_handle(
        &mut self,
        handle: Arc<Mutex<reload::Handle<filter::LevelFilter, Registry>>>,
    ) {
        *vm!(self, logging_handle) = Some(handle);
    }

    fn init_phase_1(&mut self) -> Result<()> {
        debug!("[-] Init Phase 1");

        self.call_and_resolve_method("java/lang/System", "initPhase1", "()V", &[])?;
        // Mark System as initialized — initPhase1 sets up System.out/err/in.
        // Without this, later getstatic triggers <clinit> which resets out=null.
        vm!(self, class_loader).get_mut("java/lang/System")?.init();

        debug!("[-] Init Phase 1 Done");

        Ok(())
    }

    fn init_phase_2(&mut self) -> Result<()> {
        debug!("[-] Init Phase 2");

        self.call_and_resolve_method(
            "java/lang/System",
            "initPhase2",
            "(ZZ)I",
            &[types::Slot::int(0), types::Slot::int(0)],
        )?;

        debug!("[-] Init Phase 2 Done");

        Ok(())
    }

    fn bootstrap_primitive_types(&mut self) -> Result<()> {
        for prim in crate::utils::PrimitiveType::ALL {
            vm!(self, heap)
                .alloc_primitive_class_obj( vm_mut!(self, class_loader), prim.descriptor())?;
        }
        Ok(())
    }

    fn bootstrap_user_module(&mut self, module_name: &str, user_dir: &str) -> Result<()> {
        // The classpath may be a single dir/jar OR a `:`-separated list of them
        // (real-JVM multi-entry classpath, e.g. Minecraft's 44 bundled jars).
        // Register each entry as its own module location so load_class can find
        // classes across all of them. The first entry keeps `module_name`
        // ("usermodule") for compatibility; extras get "usermodule$N".
        let entries: Vec<&str> = user_dir.split(':').filter(|s| !s.is_empty()).collect();
        for (i, entry) in entries.iter().enumerate() {
            let name = if i == 0 { module_name.to_owned() } else { format!("{module_name}${i}") };
            self.bootstrap_user_module_entry(&name, entry)?;
        }
        Ok(())
    }

    fn bootstrap_user_module_entry(&mut self, module_name: &str, user_dir: &str) -> Result<()> {
        // MUST load the modules before anything else (used during class resolution !)
        let packages = get_classnames_in_module(user_dir);
        let is_boot = super::modulemanager::is_boot_append(module_name);

        // Pre-register packages so class loading during alloc_obj can find them
        vm!(self, class_loader)
            .modulemanager
            .register_packages(module_name, &packages);

        let module_java_base_ref = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/Module")?;

        vm!(self, class_loader).modulemanager.add(
            module_java_base_ref,
            module_name,
            true,
            is_boot,
            None,
            user_dir.to_owned(),
            packages.clone(),
        );

        let module_java_base = vm!(self, heap).get_obj_view(module_java_base_ref)?;

        // Null is the boot loader.
        if is_boot { return Ok(()); }
        // Set the module's classLoader to AppClassLoader
        let app_cl = vm!(self, class_loader)
            .get("java/lang/ClassLoader")
            .ok()
            .and_then(|c| c.get_static_field("scl").ok().copied());
        if let Some(cl) = app_cl {
            module_java_base.put_field("loader", cl)?;
        }

        Ok(())
    }

    fn load_module(&mut self, module_name: &str) -> Result<()> {
        let path = format!("{}/{}", super::arguments::modules(), module_name);

        // MUST load the modules before anything else (used during class resolution !)
        let packages = if module_name == "unnamed" {
            vec![]
        } else {
            get_classnames_in_module(&path)
        };

        // Pre-register packages so class loading during alloc_obj can find them
        vm!(self, class_loader)
            .modulemanager
            .register_packages(module_name, &packages);

        let module_ref = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/Module")?;

        vm!(self, class_loader).modulemanager.add(
            module_ref,
            module_name,
            true,
            false,
            None,
            path.clone(),
            packages.clone(),
        );

        // setup primitive types since they are needed
        self.bootstrap_primitive_types()?;

        Ok(())
    }

    /// Give the modules of the bootstrap their descriptors. This runs Java code that
    /// needs `System.initPhase1` (HotSpot: ModuleBootstrap, in initPhase2).
    fn describe_modules(&mut self) -> Result<()> {
        for name in vm!(self, class_loader).modulemanager.names() {
            let module = vm!(self, class_loader).modulemanager.get_by_name(&name)?;
            let path = module.get_location().to_owned();
            // One of the classpath is named by its entry.
            let (name_in_descriptor, provides) = if name.starts_with("usermodule") || super::modulemanager::is_boot_append(&name) { (path, vec![]) }
                else { (name.clone(), crate::utils::parse_module_provides(&path)) };
            let descriptor = self.alloc_module_descriptor(&name_in_descriptor, "", "", vec![], provides)?;
            // That may have moved the module.
            let module = vm!(self, class_loader).modulemanager.get_by_name(&name)?.get_obj_ref();
            vm!(self, heap).get_obj_view(module)?.put_field("descriptor", descriptor)?;
        }
        Ok(())
    }

    // setup bootstrap class loader and relatives modules (java.base, etc)
    fn bootstrap_java_base(&mut self) -> Result<()> {
        self.load_module("java.base")
    }

    // TODO: any module but java.base should be lazily loaded
    fn bootstrap_jdk_net(&mut self) -> Result<()> {
        self.load_module("jdk.net")
    }

    fn bootstrap(&mut self, user_dir: &str) -> Result<()> {
        debug!("[-] Bootstrap");
        let _ = vm!(self, class_path).set(user_dir.to_string());

        self.bootstrap_java_base()?;
        // TODO: this should be called only if needed
        self.bootstrap_jdk_net()?;

        // create unnamed module, must be after java base init
        self.load_module("unnamed")?;

        // Before the class path, as the boot loader is asked first.
        let append = &super::arguments::arguments().boot_class_path_append;
        self.bootstrap_user_module(super::modulemanager::BOOT_APPEND, append)?;
        self.bootstrap_user_module("usermodule", user_dir)?;

        self.init_class("java/lang/System")?;

        self.thread_obj = self.create_main_thread("main")?;
        vm_direct!(self, thread_registry).register(self.vm_id, self.thread_obj.as_ref(), self.sync.clone());
        // Publish our address together with the registration (HotSpot: a thread on
        // the Threads list is fully walkable). Otherwise jt_ptr stays 0 until main's
        // first native transition / run_dispatch, and every collection coordinated
        // by ANOTHER thread in between skips main in reset_all_tlabs — main then
        // resumes bump-allocating into the evacuated, unmapped from-space. Valid
        // because JVM.main_thread is boxed: this address never changes.
        {
            let ptr = self as *const JavaThread as usize;
            vm_direct!(self, thread_registry).set_self_ptr(self.vm_id, ptr);
        }

        self.init_class("java/lang/Thread")?;

        // TODO: for some reason it is never used in initPhase1 :(
        self.init_class("java/lang/ref/Reference")?;

        // Reflection makes its instances without initializing it.
        self.init_class("java/lang/reflect/Method")?;

        self.init_class("java/lang/ref/Finalizer")?;
        // ReferenceProcessor::init_statics
        vm!(self, class_loader).get("java/lang/ref/SoftReference")?;
        vm!(self, heap).update_soft_reference_clock();

        // initializeSystemClass (should be called after register natives)
        // Initialize the system class. Called after thread initialization.
        // initPhase1
        self.init_phase_1()?;
        // Threads::initialize_java_lang_classes: what the VM itself throws.
        for name in ["OutOfMemoryError", "NullPointerException", "ClassCastException", "ArrayStoreException", "ArithmeticException",
            "StackOverflowError", "IllegalMonitorStateException", "IllegalArgumentException"] {
            self.init_class(&format!("java/lang/{name}"))?;
        }
        self.describe_modules()?;

        // Fix up module field on class mirrors created before defineModule0.
        // Like HotSpot's _fixup_module_field_list: iterate all class mirrors
        // and set their module based on which module owns their package.
        let class_names: Vec<String> = vm!(self, heap).get_class_names_iter();
        for cn in &class_names {
            if let Ok(module) = vm!(self, class_loader).modulemanager.get_module_by_class(cn) {
                let mod_ref = module.get_obj_ref();
                if let Some(class_ref) = vm!(self, heap).get_class_ref(cn) {
                    let _ = vm!(self, heap)
                        .get_obj_view(class_ref)
                        .and_then(|obj| obj.put_field("module", types::Slot::obj_ref(mod_ref)));
                }
            }
        }

        // initPhase2
        // TODO: is it needed ?
        self.init_phase_2()?;
        // initPhase3 does a lot of complex setup we don't fully support yet,
        // but we need VM.initLevel >= 4 so VM.isBooted() returns true.
        // Set it directly via the static field.
        {
            let vm_class = vm!(self, class_loader).get_mut("jdk/internal/misc/VM")?;
            vm_class.put_static_field("initLevel", types::Slot::int(4))?;
        }
        // initPhase3 also resolves the `java.security.manager` system property and
        // sets System.allowSecurityManager. With the property unset (our default),
        // its switch `default:` branch stores NEVER (=1). We skip initPhase3, so
        // replicate just that store — otherwise the field stays 0, allowSecurityManager()
        // returns true, and System.setSecurityManager(sm) SUCCEEDS instead of throwing
        // UnsupportedOperationException as it must on JDK 23 (JEP 411: the Security
        // Manager is disabled by default and permanently disallowed here).
        {
            let sys = vm!(self, class_loader).get_mut("java/lang/System")?;
            sys.put_static_field("allowSecurityManager", types::Slot::int(1))?; // NEVER
        }
        // Clear erroneous state for classes that failed during early boot
        // but should work now that all init phases are complete.
        vm!(self, erroneous_classes).clear();
        // Initialize MethodHandleNatives to set VM.javaLangInvokeInited flag.
        // In HotSpot this happens during initPhase1; we do it here after clearing
        // erroneous classes so the <clinit> can succeed.
        self.init_class("java/lang/invoke/MethodHandleNatives")?;

        // Register all loaded modules with ServicesCatalog (like HotSpot's ModuleLayer.defineModules).
        // Must happen after boot is complete so ServicesCatalog class can be loaded.
        self.register_module_services()?;
        // Clear erroneous classes that failed during registration due to ordering issues.
        // Also reset init flag so classes re-run <clinit> with full catalog available.
        let erroneous: Vec<String> = vm!(self, erroneous_classes).iter().map(|e| e.key().clone()).collect();
        vm!(self, erroneous_classes).clear();
        for name in &erroneous {
            if let Ok(c) = vm!(self, class_loader).get_mut(name) {
                c.uninit();
            }
        }

        // initPhase3 normally initializes the system class loader.
        // We call getBuiltinAppClassLoader() and set ClassLoader.scl directly.
        let app_cl = self.call_and_resolve_method(
            "java/lang/ClassLoader",
            "getBuiltinAppClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )?;
        let app_cl_type = types::Slot::obj_ref(app_cl.as_ref());
        {
            let cl_class = vm!(self, class_loader).get_mut("java/lang/ClassLoader")?;
            cl_class.put_static_field("scl", app_cl_type)?;
        }

        // Set contextClassLoader on main thread (like HotSpot does in initPhase3)
        let thread_ref = self.thread_obj.as_ref();
        vm!(self, heap)
            .get_obj_view(thread_ref)?
            .put_field("contextClassLoader", app_cl_type)?;

        // Set default JAXP factories (like HotSpot's jaxp.properties defaults)
        let prop_key = vm!(self, heap)
            .alloc_string( vm_mut!(self, class_loader), "javax.xml.parsers.SAXParserFactory")?;
        let prop_val = vm!(self, heap).alloc_string(
      vm_mut!(self, class_loader),
            "com.sun.org.apache.xerces.internal.jaxp.SAXParserFactoryImpl",
        )?;
        let _ = self.call_and_resolve_method(
            "java/lang/System",
            "setProperty",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[
                types::Slot::obj_ref(prop_key),
                types::Slot::obj_ref(prop_val),
            ],
        );
        let prop_key2 = vm!(self, heap).alloc_string(
      vm_mut!(self, class_loader),
            "javax.xml.parsers.DocumentBuilderFactory",
        )?;
        let prop_val2 = vm!(self, heap).alloc_string(
      vm_mut!(self, class_loader),
            "com.sun.org.apache.xerces.internal.jaxp.DocumentBuilderFactoryImpl",
        )?;
        let _ = self.call_and_resolve_method(
            "java/lang/System",
            "setProperty",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[
                types::Slot::obj_ref(prop_key2),
                types::Slot::obj_ref(prop_val2),
            ],
        );

        // Bootstrap complete — spawn all deferred threads.
        // Like HotSpot: threads created during initPhase1-3 are started after VM is ready.
        vm!(self, bootstrap_complete).store(true, std::sync::atomic::Ordering::Relaxed);
        let deferred: Vec<(bool, Box<dyn FnOnce() + Send>)> = std::mem::take(vm!(self, deferred_threads));
        for (is_daemon, spawn_fn) in deferred {
          let builder = std::thread::Builder::new().stack_size(crate::native::native_impl::STACK_SIZE);
          let handle = builder.spawn(spawn_fn).expect("thread spawn failed");
          // Daemon threads don't keep the VM alive for DestroyJavaVM (join_all only
          // waits on non-daemon `handles`) — but we DO keep their handles in a
          // separate list so JVM::drop can join them (bounded) at teardown, so a
          // dropped VM's daemons quiesce before the next VM in the same process
          // starts (else they race it → the multi-VM teardown SIGSEGV).
          if is_daemon {
            vm_direct!(self, thread_registry).add_daemon_handle(handle);
          } else {
            vm_direct!(self, thread_registry).add_handle(handle);
          }
        }

        Ok(())
    }

    fn bootstrap_mock(&mut self, user_dir: &str) -> Result<()> {
        debug!("[-] Bootstrap Mock");

        self.bootstrap_java_base()?;

        self.bootstrap_user_module("usermodule", user_dir)?;
        self.describe_modules()?;

        Ok(())
    }

    pub(crate) fn _get_counter(&self) -> u64 {
        self.counter
    }

    pub(crate) fn get_current_frame(&self) -> Result<&frame::Frame> {
        self.frames
            .last()
            .ok_or_eyre(errors::InternalError::FrameNotFound)
    }

    pub(crate) fn get_current_frame_mut(&mut self) -> Result<&mut frame::Frame> {
        self.frames
            .last_mut()
            .ok_or_eyre(errors::InternalError::FrameNotFound)
    }

    fn create_main_thread(&mut self, name: &str) -> Result<types::Slot> {
        // HotSpot bootstraps two groups: the private no-arg "system" group, then
        // a "main" child group (new ThreadGroup(system, "main")). The main thread
        // belongs to the "main" group — not "system" (Thread.getThreadGroup tests
        // and many frameworks assume the main thread's group is named "main").
        let system_group_obj = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/ThreadGroup")?;
        self.call_and_resolve_method(
            "java/lang/ThreadGroup",
            "<init>",
            "()V",
            &[types::Slot::obj_ref(system_group_obj)],
        )?;
        let main_group_name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "main")?;
        let thread_group_obj = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/ThreadGroup")?;
        self.call_and_resolve_method(
            "java/lang/ThreadGroup",
            "<init>",
            "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V",
            &[
                types::Slot::obj_ref(thread_group_obj),
                types::Slot::obj_ref(system_group_obj),
                types::Slot::obj_ref(main_group_name),
            ],
        )?;

        self.set_main_thread_group(thread_group_obj);

        let name_string = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;

        let thread_obj = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/Thread")?;

        self.thread_obj = types::Slot::obj_ref(thread_obj);

        self.call_and_resolve_method(
            "java/lang/Thread",
            "<init>",
            "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V",
            &[
                types::Slot::obj_ref(thread_obj),
                types::Slot::obj_ref(thread_group_obj),
                types::Slot::obj_ref(name_string),
            ],
        )?;

        // Mark the main thread as running: Thread.isAlive() == (eetop != 0).
        // Without this the main thread reports !isAlive (worker threads set it
        // in their spawn path, but the main thread never did).
        self.set_eetop(1)?;

        let tid = vm!(self, heap).get_obj_view(thread_obj)?.get_field("tid")?.as_long();
        vm!(self, next_thread_id).fetch_max(tid + 1, std::sync::atomic::Ordering::Relaxed);
        Ok(types::Slot::obj_ref(thread_obj))
    }

    fn alloc_set(&mut self, elements: Vec<types::Slot>) -> Result<types::Slot> {
        // create the object
        let set_ref = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/util/HashSet")?;

        // init
        self.call_and_resolve_method(
            "java/util/HashSet",
            "<init>",
            "(I)V",
            &[
                types::Slot::obj_ref(set_ref),
                types::Slot::int(elements.len() as i32),
            ],
        )?;

        // populate the set
        for e in elements {
            self.call_and_resolve_method(
                "java/util/HashSet",
                "add",
                "(Ljava/lang/Object;)Z",
                &[types::Slot::obj_ref(set_ref), e],
            )?;
        }

        Ok(types::Slot::obj_ref(set_ref))
    }

    fn register_module_services(&mut self) -> Result<()> {
        // (module oop, location) pairs straight from the name-keyed table — no
        // oop-keyed lookup (Part C: the manager no longer supports get(oop)).
        let module_info: Vec<(ju4, String)> =
            vm!(self, class_loader).modulemanager.all_ref_and_location();

        // Register with the boot loader's ServicesCatalog (used by BootLoader.getServicesCatalog())
        let boot_catalog = self.call_and_resolve_method(
            "jdk/internal/loader/BootLoader",
            "getServicesCatalog",
            "()Ljdk/internal/module/ServicesCatalog;",
            &[],
        )?;
        {
            let cat_ref = boot_catalog.as_ref();
            // For each module, ensure its descriptor has provides populated from module-info.class
            for (mod_ref, module_location) in &module_info {
                let mod_ref = *mod_ref;
                let module_location = module_location.clone();
                if module_location.is_empty() {
                    continue;
                }
                let provides_decls = crate::utils::parse_module_provides(&module_location);

                if provides_decls.is_empty() {
                    continue;
                }

                // Update the module's descriptor provides field
                if let Ok(mod_inst) = vm!(self, heap).get_obj_view(mod_ref) {
                    let desc_ref = mod_inst
                        .get_field("descriptor")
                        .map(|s| s.as_ref())
                        .unwrap_or(0);
                    if desc_ref != 0 {
                        // Build provides Set
                        let mut provides_entries = vec![];
                        for (service, impls) in &provides_decls {
                            let prov_ref = vm!(self, heap)
                                .alloc_obj(
      vm_mut!(self, class_loader),
                                    "java/lang/module/ModuleDescriptor$Provides",
                                )
                                .ok();
                            if let Some(prov_ref) = prov_ref {
                                let svc_str = vm!(self, heap)
                                    .alloc_string(
      vm_mut!(self, class_loader),
                                        &service.replace('/', "."),
                                    )
                                    .ok();
                                let mut impl_strs = vec![];
                                for imp in impls {
                                    if let Ok(s) = vm!(self, heap).alloc_string(
      vm_mut!(self, class_loader),
                                        &imp.replace('/', "."),
                                    ) {
                                        impl_strs.push(types::Slot::obj_ref(s));
                                    }
                                }
                                let providers_list = self.alloc_list(impl_strs).ok();
                                if let (Some(svc), Some(plist)) = (svc_str, providers_list) {
                                    let _ =
                                        vm!(self, heap).get_obj_view(prov_ref).and_then(|p| {
                                            p.put_field("service", types::Slot::obj_ref(svc))?;
                                            p.put_field("providers", plist)?;
                                            Ok(())
                                        });
                                    provides_entries.push(types::Slot::obj_ref(prov_ref));
                                }
                            }
                        }
                        if let Ok(provides_set) = self.alloc_set(provides_entries) {
                            let _ = vm!(self, heap)
                                .get_obj_view(desc_ref)
                                .and_then(|d| d.put_field("provides", provides_set));
                        }
                    }
                }

                // Only register BOOT-loader modules in the boot catalog. Modules
                // defined to the platform/app loader (e.g. jdk.localedata) already
                // have their services in their own loader's catalog via the normal
                // module wiring; re-registering them here makes ServiceLoader find
                // every provider TWICE (boot-null iterator + platform iterator both
                // yield it) → e.g. `Set.of(localeTags)` throws "duplicate element".
                let mod_loader = vm!(self, heap).get_obj_view(mod_ref)
                    .and_then(|m| m.get_field("loader"))
                    .map(|s| s.as_ref())
                    .unwrap_or(0);
                if mod_loader != 0 {
                    continue; // non-boot module: its catalog is already populated
                }
                let reg_result = self.call_and_resolve_method(
                    "jdk/internal/module/ServicesCatalog",
                    "register",
                    "(Ljava/lang/Module;)V",
                    &[types::Slot::obj_ref(cat_ref), types::Slot::obj_ref(mod_ref)],
                );
                let _ = reg_result;
            }
        }

        let _platform_cl = self.call_and_resolve_method(
            "java/lang/ClassLoader",
            "getPlatformClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )?;

        Ok(())
    }

    fn alloc_list(&mut self, elements: Vec<types::Slot>) -> Result<types::Slot> {
        let list_ref = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/util/ArrayList")?;
        self.call_and_resolve_method(
            "java/util/ArrayList",
            "<init>",
            "()V",
            &[types::Slot::obj_ref(list_ref)],
        )?;
        for e in elements {
            self.call_and_resolve_method(
                "java/util/ArrayList",
                "add",
                "(Ljava/lang/Object;)Z",
                &[types::Slot::obj_ref(list_ref), e],
            )?;
        }
        Ok(types::Slot::obj_ref(list_ref))
    }

    pub fn alloc_module_descriptor(
        &mut self,
        name: &str,
        version: &str,
        main_class: &str,
        packages: Vec<String>,
        provides_decls: Vec<(String, Vec<String>)>,
    ) -> Result<types::Slot> {
        let name_obj = vm!(self, heap)
            .alloc_string( vm_mut!(self, class_loader), &class_to_dotclass(name))?;

        let version_obj = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), version)?;

        let main_class_obj = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), main_class)?;

        let modifiers = self.alloc_set(vec![])?;

        let requires = self.alloc_set(vec![])?;

        let exports = self.alloc_set(vec![])?;

        let opens = self.alloc_set(vec![])?;

        let uses = self.alloc_set(vec![])?;

        // Build provides set from module-info.class declarations
        let mut provides_entries = vec![];
        for (service, impls) in &provides_decls {
            let provides_ref = vm!(self, heap).alloc_obj(
      vm_mut!(self, class_loader),
                "java/lang/module/ModuleDescriptor$Provides",
            )?;
            let service_str = vm!(self, heap)
                .alloc_string( vm_mut!(self, class_loader), &service.replace('/', "."))?;
            let mut impl_strs = vec![];
            for imp in impls {
                impl_strs.push(types::Slot::obj_ref(
                    vm!(self, heap)
                        .alloc_string( vm_mut!(self, class_loader), &imp.replace('/', "."))?,
                ));
            }
            let providers_list = self.alloc_list(impl_strs)?;
            let provides_obj = vm!(self, heap).get_obj_view(provides_ref)?;
            provides_obj.put_field("service", types::Slot::obj_ref(service_str))?;
            provides_obj.put_field("providers", providers_list)?;
            provides_entries.push(types::Slot::obj_ref(provides_ref));
        }
        let provides = self.alloc_set(provides_entries)?;

        let mut packages_vec = vec![];

        for p in packages {
            let p_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &p)?;

            packages_vec.push(types::Slot::obj_ref(p_ref));
        }

        let packages = self.alloc_set(packages_vec)?;

        let descriptor_ref = vm!(self, heap)
            .alloc_obj( vm_mut!(self, class_loader), "java/lang/module/ModuleDescriptor")?;

        let descriptor = vm!(self, heap).get_obj_view(descriptor_ref)?;

        descriptor.put_field("name", types::Slot::obj_ref(name_obj))?;

        descriptor.put_field("rawVersionString", types::Slot::obj_ref(version_obj))?;

        descriptor.put_field("modifiers", modifiers)?;

        descriptor.put_field("requires", requires)?;

        descriptor.put_field("exports", exports)?;

        descriptor.put_field("opens", opens)?;

        descriptor.put_field("uses", uses)?;

        descriptor.put_field("provides", provides)?;

        descriptor.put_field("packages", packages)?;

        descriptor.put_field("mainClass", types::Slot::obj_ref(main_class_obj))?;

        Ok(types::Slot::obj_ref(descriptor_ref))
    }

    pub(crate) fn get_current_thread_obj(&self) -> types::Slot {
        self.thread_obj
    }

    pub(crate) fn set_boot_loader_unnamed_module(&mut self, module_ref: ju4) {
        // Route the oop into the VmGlobal OopStorage (rooted wholesale by the
        // collector); remember only its stable slot id here. D1.
        let prev = *vm!(self, boot_loader_unnamed_module);
        let slot = vm!(self, heap).set_boot_unnamed_module(prev, module_ref);
        *vm!(self, boot_loader_unnamed_module) = Some(slot);
        vm!(self, class_loader).modulemanager.set_boot_unnamed_module(module_ref);
    }

    /// Convert a type-erased Report into a heap-allocated PendingException.
    /// This is the ONLY place that downcasts — called once per exception, never on the hot path.
    #[inline(never)]
    pub(crate) fn report_to_exception(&mut self, err: &color_eyre::eyre::Report) -> errors::PendingException {
        // Fast path: already a PendingException (new-style throw sites)
        if let Some(pe) = err.downcast_ref::<errors::PendingException>() {
            return *pe;
        }
        // Legacy path: InternalError → alloc only
        if let Some(ie) = err.downcast_ref::<errors::InternalError>() {
            let err_str = format!("{}", ie);
            if err_str.contains("got Null") {
                return self.alloc_exception("java/lang/NullPointerException");
            }
            // Class loader raises CNFE as a plain "ClassNotFoundException: <name>"
            // eyre Report. Real Java treats CNFE as a recoverable Java exception
            // (Class.forName, libraries probing for optional deps, etc. catch it
            // and degrade gracefully). Wrapping it in InternalError makes the
            // failure look fatal to user code that would otherwise recover —
            // observed with log4j's MulticastDnsAdvertiser probing for
            // javax.jmdns.JmDNS, which is intended to be optional.
            if let Some(rest) = err_str.strip_prefix("ClassNotFoundException: ") {
                return self.alloc_exception_msg("java/lang/ClassNotFoundException", rest);
            }
            return self.alloc_exception_msg("java/lang/InternalError", &err_str);
        }
        let err_str = format!("{}", err);
        // Same CNFE prefix check for plain eyre Reports (some sites raise
        // `eyre!("ClassNotFoundException: ...")` without going through InternalError).
        if let Some(rest) = err_str.strip_prefix("ClassNotFoundException: ") {
            return self.alloc_exception_msg("java/lang/ClassNotFoundException", rest);
        }
        // ClassFormatError from the class-file parser (bad magic, truncated
        // stream, etc.) is a recoverable LinkageError that user code catches —
        // e.g. ClassLoader.defineClass on invalid bytes. Map it to a real
        // java.lang.ClassFormatError instead of a fatal InternalError.
        if let Some(rest) = err_str.strip_prefix("ClassFormatError: ") {
            return self.alloc_exception_msg("java/lang/ClassFormatError", rest);
        }
        // Frame-depth overflow (the push paths raise `eyre!("StackOverflowError:
        // frame depth N ...")`) is a recoverable Java error, not an InternalError
        // — user code and libraries catch StackOverflowError. Map it so the
        // resident-loop hot push (and the cold push paths) surface a catchable
        // java.lang.StackOverflowError.
        if err_str.starts_with("StackOverflowError") {
            return self.alloc_exception("java/lang/StackOverflowError");
        }
        // Unknown error → InternalError
        self.alloc_exception_msg("java/lang/InternalError", &err_str)
    }

    #[allow(dead_code)]
    pub fn run(&mut self) -> Result<()> {
        self.run_dispatch()
    }

    /// LauncherHelper.checkAndLoadMain: initialize the class whose main method the launcher
    /// calls, and look for that. False: there is none, or that threw, which is reported.
    pub fn initialize_main_class(&mut self, class_name: &str, method_name: &str, descriptor: &str) -> bool {
        self.publish_main_thread();
        let name = class_name.replace('/', ".");
        if let Err(e) = self.init_class(class_name) {
            let exception = self.report_to_exception(&e).0;
            if vm!(self, heap).classname_of(exception) == "java/lang/ClassNotFoundException" {
                eprintln!("Error: Could not find or load main class {name}\nCaused by: java.lang.ClassNotFoundException: {name}");
            } else {
                self.dispatch_uncaught_exception(exception);
            }
            return false;
        }
        if vm!(self, class_loader).resolve_method_ptr(class_name, method_name, descriptor, false).is_none() {
            eprintln!("Error: Main method not found in class {name}, please define the main method as:\n   \
                public static void main(String[] args)\nor a JavaFX application class must extend javafx.application.Application");
            return false;
        }
        true
    }

    fn publish_main_thread(&self) {
        vm_direct!(self, thread_registry).set_self_ptr(self.vm_id, self as *const JavaThread as usize);
    }

    pub fn run_dispatch(&mut self) -> Result<()> {
        // Publish the main thread's stable JavaThread address BEFORE running any
        // bytecode. We are now at the final resting location (run_dispatch is
        // called on the settled JVM), the same address transition_to_native would
        // capture. Without this, main runs pure Java (e.g. an enum <clinit> chain)
        // with jt_ptr=0, so a daemon-coordinated STW GC cannot walk main's frames
        // (collect_gc_roots requires jt_ptr != 0) → main's live receivers aren't
        // rooted → stale after evacuation (the reuse Enum.<init> survivor). 1:1
        // with HotSpot, where every JavaThread is on the Threads list with a live
        // stack base from the moment it can run Java.
        self.publish_main_thread();
        let result = self.dispatch_loop(0);
        if let Err(ref e) = result {
          eprintln!("[JVM] {}", e);
          self.dump_frames();
        }
        Ok(())
    }

    pub(crate) fn dump_frames(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dump_frames_inner()));
    }

    fn dump_frames_inner(&self) {
        let heap_len = vm!(self, heap).heap_len() as ju4;
        eprintln!("[FRAMES] {} frames (heap_len={}):", self.frames.len(), heap_len);
        for (i, f) in self.frames.iter().rev().enumerate().take(15) {
          eprintln!("  #{} {}.{}{} pc={}", i, f.get_classname(), f.get_method_name(), f.get_method_type(), f.get_pc());
          let locals = f.get_locals_slice(self.arena.buf());
          let num_locals = locals.len().min(8);
          if num_locals > 0 {
            let local_strs: Vec<String> = locals[..num_locals].iter().enumerate().map(|(j, s)| {
              let r = s.as_ref();
              if s.0 == 0 { return format!("l{}=null", j); }
              if r > 0 && r < heap_len {
                let cn = vm!(self, heap).classname_of(r);
                if cn != "?" {
                  return format!("l{}={}@{}", j, cn.split('/').next_back().unwrap_or("?"), r);
                }
              }
              format!("l{}={:#x}({})", j, s.0, s.0 as i64)
            }).collect();
            eprintln!("    locals: [{}]", local_strs.join(", "));
          }
          let stack = f.get_stack_slice(self.arena.buf());
          let num_stack = stack.len().min(5);
          if num_stack > 0 {
            let stack_strs: Vec<String> = stack[..num_stack].iter().enumerate().map(|(j, s)| {
              let r = s.as_ref();
              if s.0 == 0 { return format!("s{}=null", j); }
              if r > 0 && r < heap_len {
                let cn = vm!(self, heap).classname_of(r);
                if cn != "?" {
                  return format!("s{}={}@{}", j, cn.split('/').next_back().unwrap_or("?"), r);
                }
              }
              format!("s{}={:#x}({})", j, s.0, s.0 as i64)
            }).collect();
            eprintln!("    stack:  [{}]", stack_strs.join(", "));
          }
        }
    }

    pub(crate) fn run_frame_dispatch(&mut self) -> Result<types::Slot> {
        self.run_frames_from(self.frames.len())
    }

    /// Run until the `depth`th frame returns. Its result.
    pub(crate) fn run_frames_from(&mut self, depth: usize) -> Result<types::Slot> {
        self.dispatch_loop(depth).map(|v| v.unwrap_or(types::Slot::NONE))
    }

    #[inline(never)]
    #[cfg(feature = "progress-logging")]
    fn periodic_check(&mut self, frame: &frame::Frame) {
        if self.sync.is_shutdown() { Self::unwind_for_shutdown(); }
        if log::log_enabled!(log::Level::Info) {
            log::info!(
                "{}M | {}.{} | {}f | {:?}",
                self.counter / 1_000_000,
                frame.get_classname(),
                frame.get_method_name(),
                self.frames.len(),
                std::thread::current().name().unwrap_or("unnamed"),
            );
        }
        if log::log_enabled!(log::Level::Debug) && !vm!(self, trace_filter).is_empty()
            && vm!(self, trace_filter).iter().any(|f| frame.get_classname().contains(f.as_str()))
        {
            let fpc = frame.get_pc();
            let stack_repr: String = frame
                .get_stack_slice(self.arena.buf())
                .iter()
                .rev()
                .take(5)
                .map(|v| format!("{}", v))
                .collect::<Vec<_>>()
                .join(", ");
            let cn = frame.get_classname().to_owned();
            let mn = frame.get_method_name().to_owned();
            eprintln!(
                "[TRACE] #{} {}.{} pc={} | stack_top=[{}]",
                self.counter, cn, mn, fpc, stack_repr
            );
        }
    }

    fn dispatch_loop(&mut self, min_frames: usize) -> Result<Option<types::Slot>> {
        // Running Java ⇒ hold HeapAccess (runtime::safepoint). Idempotent (no-op
        // if already held, e.g. a native re-entered dispatch). A collector's
        // stop_the_world() blocks until we drop this at a poll.
        self.acquire_heap_access();
        #[cfg(jit)]
        self.compiled.machine.enter_stack();
        self.dispatch_loop_inner(min_frames)
    }

    fn dispatch_loop_inner(&mut self, min_frames: usize) -> Result<Option<types::Slot>> {
        let jvm_ptr = self as *mut JavaThread;

        // Arena base pointer — LOOP-INVARIANT for the whole dispatch_loop. The
        // FrameArena is fixed-capacity and never reallocates (arena.rs: "MUST
        // NOT grow after creation"), and `self.arena` is never reassigned mid-
        // dispatch, so this pointer is stable across every frame transition.
        // Hoisted out of 'run so it's not re-fetched on each call/return — one
        // of two 'run reloads per method call (see FLAT_FRAME_PHASE4_PLAN /
        // the per-call instruction-count analysis).
        let arena_ptr = self.arena.as_mut_ptr();

        // Threaded fast-path context (see threaded.rs); frame/cls are
        // refreshed before each entry.
        let mut tctx = threaded::Ctx {
            arena_ptr,
            frame: std::ptr::null_mut(),
            cls: std::ptr::null(),
            jvm: jvm_ptr,
            min_frames,
            rettrace: *threaded::RETTRACE_ON.get_or_init(|| std::env::var_os("JVMCRAFT_RETTRACE").is_some()),
            #[cfg(jit)]
            table: if vm!(self, compile_broker).is_some() { threaded::COUNTING_TABLE.as_ptr() } else { threaded::TABLE.as_ptr() },
            #[cfg(jit)]
            result: None,
            poll: vm_direct!(self, world).poll().word(),
            async_exc: &self.async_exception as *const types::Slot,
        };

        // ═══ "run:" label — reload frame state ═══
        #[allow(unused_labels)]
        'run: loop {
            if self.frames.len() < min_frames || self.frames.is_empty() {
                return Ok(None);
            }

            // Method-entry safepoint. Every frame transition reloads here;
            // covers non-looping flows (deep allocation chains in <clinit>,
            // straight-line bytecode that never branches backward).
            if self.sync.is_shutdown() {
                return Err(eyre!("thread shutdown"));
            }
            // KEYTRACE (JVMCRAFT_KEYTRACE=Class.method or Class.method#N): at entry to
            // the named method, count DISTINCT values of LOCAL SLOT N (default slot 0 =
            // first local / `this` for instance methods) vs TOTAL calls — the livelock
            // detector. A livelock shows total climbing while distinct plateaus (same
            // few inputs reprocessed forever); real progress shows distinct climb.
            // The `#N` selector keys on an arbitrary local (e.g. a method ARG: for an
            // instance method (long,int,...) local0=this, local1-2=the long (cat2),
            // local3=the int) — how to observe an argument's value distribution without
            // an arg-tracer. Also logs a small histogram bucket (val<=33 / <=64 / >64)
            // to see e.g. how many chunk ticket levels cross the FULL threshold (<=33).
            // Env read ONCE (cached) so this is zero-overhead when unset.
            {
                // Spec: Class.method[(descriptor)][#N] — optional (descriptor) to
                // disambiguate overloads (matched against get_method_type), optional
                // #N to key on local slot N (default 0). Stored as (name, desc?, slot).
                static KEYTRACE_SPEC: std::sync::OnceLock<Option<(String, Option<String>, usize)>> = std::sync::OnceLock::new();
                let spec = KEYTRACE_SPEC.get_or_init(|| {
                    std::env::var("JVMCRAFT_KEYTRACE").ok().map(|s| {
                        // split off #N (must be after any descriptor)
                        let (head, idx) = match s.rfind('#') {
                            Some(h) => (s[..h].to_string(), s[h + 1..].parse::<usize>().unwrap_or(0)),
                            None => (s.clone(), 0usize),
                        };
                        // split off (descriptor)
                        match head.find('(') {
                            Some(p) => (head[..p].to_string(), Some(head[p..].to_string()), idx),
                            None => (head, None, idx),
                        }
                    })
                });
                if let Some((spec, desc, slot_off)) = spec {
                    thread_local! {
                        // (distinct values, total calls, count<=33, count<=64, count>64)
                        static KT: std::cell::RefCell<(std::collections::HashSet<u64>, u64, u64, u64, u64)>
                            = std::cell::RefCell::new((std::collections::HashSet::new(), 0, 0, 0, 0));
                    }
                    let f = unsafe { &*(self.frames.last().unwrap() as *const frame::Frame) };
                    let name_match = format!("{}.{}", f.get_classname(), f.get_method_name()) == *spec;
                    let desc_match = desc.as_ref().is_none_or(|d| f.get_method_type() == d);
                    if name_match && desc_match {
                        let key = self.arena.buf().get(f.local_start + slot_off).map(|s| s.0).unwrap_or(0);
                        let ival = key as i64;
                        KT.with(|c| {
                            let mut c = c.borrow_mut();
                            c.0.insert(key);
                            c.1 += 1;
                            if ival <= 33 { c.2 += 1; } else if ival <= 64 { c.3 += 1; } else { c.4 += 1; }
                            if c.1 <= 8 || c.1 % 2000 == 0 {
                                eprintln!("[KEYTRACE] {}#{} calls={} distinct={} last={:#x}({}) le33={} le64={} gt64={}",
                                    spec, slot_off, c.1, c.0.len(), key, ival, c.2, c.3, c.4);
                            }
                        });
                    }
                }
            }
            if vm_direct!(self, world).poll_armed() { self.safepoint_in_interpreter(); }
            // Async exception from a handshake (closeScope0): thrown before
            // the instruction this frame resumes at. frame.pc is one past the
            // throwing bci by convention (handlers match on pc - 1).
            if self.async_exception.0 != 0 && self.pending_exception.is_none() {
                if let Some(f) = self.frames.last_mut() { f.pc += 1; }
                if let Some(exc_ref) = self.take_async_exception().then(|| self.take_pending()).flatten() {
                    match self.handle_java_exception(exc_ref, min_frames) {
                        Ok(Some(_)) => continue 'run,
                        Ok(None) => {
                            self.pending_exception = Some(exc_ref);
                            return Ok(None);
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            // HEARTBEAT (JVMCRAFT_GC_HEARTBEAT=1): periodically report live
            // arena bytes vs threshold + RSS, so we can SEE whether object
            // allocation approaches -Xmx (GC should then fire) or whether
            // resident memory grows OUTSIDE the field arena (native/leaked/
            // fragmentation) where the threshold never sees it. Reuses the
            // existing dispatch counter for rate-limiting.
            self.counter = self.counter.wrapping_add(1);
            if self.counter & 0x1FFFFFF == 0
                && std::env::var("JVMCRAFT_GC_HEARTBEAT").as_deref() == Ok("1") {
                let (used, thr) = vm!(self, heap).gc_heartbeat();
                eprintln!("[GC_HEARTBEAT] arena_used={}MB threshold={}MB rss={}MB",
                    used / (1024*1024), thr / (1024*1024),
                    crate::runtime::heap::process_rss_mb());
            }
            #[cfg(feature = "progress-logging")]
            {
                self.counter = self.counter.wrapping_add(64);
                if self.counter & 0xFFFFFF == 0 {
                    let f = unsafe { &*(self.frames.last().unwrap() as *const frame::Frame) };
                    self.periodic_check(f);
                }
            }

            // Load frame pointer for this transition. (arena_ptr is hoisted
            // above 'run — it's loop-invariant.)
            //
            // These are `mut` (DISPATCH_RESIDENT_PLAN Step 2): the resident
            // invoke/return paths (Steps 3-4) reassign them in place to the
            // new top frame and `continue 'dispatch`, instead of breaking out
            // and re-entering 'run for a full reload. In Step 2 nothing
            // reassigns them yet — the `mut` is behavior-neutral scaffolding.
            #[allow(unused_mut)]
            let mut frame = unsafe { &mut *(self.frames.last_mut().unwrap() as *mut frame::Frame) };
            #[allow(unused_mut)]
            let mut code: *const u8 = frame.code_ptr;

            // Local PC — lives in a register, only synced to frame.pc on cold ops.
            let mut lpc = frame.pc;

            // Register-resident operand-stack top. Shadows `frame.stack_top`
            // the same way `lpc` shadows `frame.pc`: hot opcodes will be
            // migrated (incrementally) to read/advance `sp` directly, never
            // touching `frame.stack_top`; cold opcodes sync via `sync_sp!()` /
            // `reload_sp!()`.
            //
            // INVARIANT during migration: an opcode arm either (a) is "sp-aware"
            // — it owns `sp` and never reads/writes `frame.stack_top`, or (b) is
            // "frame-based" — it reads/writes `frame.stack_top` and is bracketed
            // by sync_sp!()/reload_sp!(). Mixing the two without a bracket
            // corrupts the stack. Until any hot op is migrated (Step 1+), ALL
            // arms are frame-based and `sp` is unused scaffolding.
            #[allow(unused_variables, unused_mut)]
            let mut sp = hot_ops::Sp::at(arena_ptr, frame.stack_top);
            #[allow(unused_variables, unused_mut)]
            let mut locals_base = unsafe { arena_ptr.add(frame.local_start) };

            // ═══ dispatch loop — like HotSpot's "opcode_switch:" ═══
            'dispatch: loop {
                // throw! — allocate exception, set pending, break to handler
                macro_rules! throw {
                    ($jvm:expr, $class:expr) => {{
                        frame.pc = lpc; // before the allocation: it records the stack trace
                        let exc = $jvm.alloc_exception($class);
                        $jvm.pending_exception = Some(exc.0);
                        frame.stack_top = sp.index(arena_ptr); // SP-PIN: spill before exception unwind
                        break 'dispatch;
                    }};
                }

                // safepoint!(N) — bump the instruction counter by N and run
                // the shutdown + progress-log check when `counter & 0xFFF == 0`.
                // Inserted at backward-branch sites only (matches HotSpot's
                // `do_backedge_checks_only` model: safepoint polls happen on
                // back-branch and method-entry, never per-bytecode).
                //
                // The N parameter approximates "how many bytecodes did we
                // execute since the last safepoint" — for a simple loop body
                // it's the unrolled count of opcodes traversed before the
                // backward branch fires. We don't need precision; the check
                // just needs to fire often enough to allow shutdown.
                // safepoint!(N) — backward-branch GC poll: one relaxed load per back-edge.
                macro_rules! safepoint {
                    ($n:expr) => {{
                        let _ = $n;
                        // WorldLock poll: a collection is pending → park
                        // (submit roots, drop HeapAccess, block until done).
                        if vm_direct!(self, world).poll_armed() {
                            frame.pc = lpc;
                            frame.stack_top = sp.index(arena_ptr);
                            let jvm = unsafe { &mut *jvm_ptr };
                            jvm.safepoint_in_interpreter();
                        }
                        // Handshake async exception: thrown at the branch
                        // target (pc one past it, handlers match pc - 1).
                        if self.async_exception.0 != 0 && self.pending_exception.is_none() {
                            frame.pc = lpc + 1;
                            frame.stack_top = sp.index(arena_ptr);
                            self.take_async_exception();
                            break 'dispatch;
                        }
                    }};
                }

                // sync_sp! / reload_sp! — bridge the register-resident `sp` and
                // the canonical `frame.stack_top`. Call sync_sp!() before any
                // frame-based opcode / cold-path call / suspension point that
                // reads or mutates the operand stack via `frame`; call
                // reload_sp!() after it returns into sp-aware code. Mirrors the
                // `frame.pc = lpc` / `lpc = frame.pc` pattern. (Unused until Step 1 migrates
                // the first hot opcode to be sp-aware.)
                #[allow(unused_macros)]
                macro_rules! sync_sp   { () => {{ frame.stack_top = sp.index(arena_ptr); }}; }
                #[allow(unused_macros)]
                macro_rules! reload_sp { () => {{ sp = hot_ops::Sp::at(arena_ptr, frame.stack_top); }}; }

                // reload_frame! — the resident retarget (DISPATCH_RESIDENT_PLAN
                // Steps 3-4). Mirrors the 'run loop body inline: poll the
                // method-entry safepoint, then reassign frame/code/lpc
                // to the new top frame. invoke (Step 3) calls this after a
                // successful push, and return (Step 4) after a pop, instead of
                // `break 'dispatch` → 'run rebuild — one frames.last_mut() per
                // transition, no loop re-entry. This is what lets the loop stay
                // resident across calls, like HotSpot's interpreter.
                //
                // The CALLER is responsible for the depth guard (return must
                // `return Ok(..)` when frames.len() < min_frames BEFORE calling
                // this); on the invoke path a successful push always leaves a
                // frame, so the guard can't trip here. It skips the
                // exception-handler tail: the success paths set no pending
                // exception (has_pending is checked before the retarget).
                #[allow(unused_macros)]
                macro_rules! reload_frame {
                    () => {{
                        // Method-entry safepoint poll (Zero RETURN_SAFEPOINT). Bare
                        // armed-flag load, no counter — see the 'run-top poll.
                        if self.sync.is_shutdown() {
                            return Err(eyre!("thread shutdown"));
                        }
                        #[cfg(feature = "progress-logging")]
                        {
                            self.counter = self.counter.wrapping_add(64);
                            if self.counter & 0xFFFFFF == 0 {
                                let f = unsafe { &*(self.frames.last().unwrap() as *const frame::Frame) };
                                self.periodic_check(f);
                            }
                        }
                        frame = unsafe { &mut *(self.frames.last_mut().unwrap() as *mut frame::Frame) };
                        code = frame.code_ptr;
                        lpc = frame.pc;
                        sp = hot_ops::Sp::at(arena_ptr, frame.stack_top);
                        locals_base = unsafe { arena_ptr.add(frame.local_start) };
                    }};
                }

                // if<cond>: pop one int, compare to zero, branch on $cmp.
                // Used by the constant 0x99..0x9e arms so `op` need not stay
                // live across the jump-table branch. `$pc` is passed in
                // because macro hygiene binds free idents at the definition
                // site (before `let pc`).
                macro_rules! if_zero {
                    ($pc:expr, $cmp:tt) => {{
                        let val = unsafe { hot_ops::arena_read_int(arena_ptr, sp - 1) };
                        sp -= 1;
                        let hi = unsafe { *code.add($pc + 1) } as u16;
                        let lo = unsafe { *code.add($pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = $pc + 3;
                        if val $cmp 0 {
                            lpc = ($pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }};
                }

                // if_icmp<cond>: pop two ints, compare, branch on $cmp.
                macro_rules! if_icmp {
                    ($pc:expr, $cmp:tt) => {{
                        let b = unsafe { hot_ops::arena_read_int(arena_ptr, sp - 1) };
                        let a = unsafe { hot_ops::arena_read_int(arena_ptr, sp - 2) };
                        sp -= 2;
                        let hi = unsafe { *code.add($pc + 1) } as u16;
                        let lo = unsafe { *code.add($pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = $pc + 3;
                        if a $cmp b {
                            lpc = ($pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }};
                }

                // Method return. `$slots` = stack slots the return value
                // occupies (0 void, 1 i/f/a, 2 l/d). `$cat2` = whether to
                // push the value into two caller slots. Constant arms call
                // this so `op` need not survive the jump-table branch.
                macro_rules! do_return {
                    ($pc:expr, $slots:expr, $cat2:expr) => {{
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = $pc;
                        frame.stack_top = sp.index(arena_ptr); // SP-PIN: spill before return reads/pops stack
                        let ret_val = if $slots == 0 {
                            None
                        } else {
                            frame.stack_top -= $slots;
                            Some(unsafe { hot_ops::arena_read_slot(arena_ptr, frame.stack_top) })
                        };
                        // RETTRACE (JVMCRAFT_RETTRACE=spec[,spec...]): log a method's
                        // return value each time it returns — the livelock probe (a
                        // constant >0 forever = re-injection; 0 = should have exited;
                        // oscillating = diverging math). Each spec is `Class.method` or
                        // `Class.method(descriptor)` (the paren form disambiguates an
                        // OVERLOADED name by exact descriptor). MULTIPLE comma-separated
                        // specs are matched in ONE run (per-spec call counters) so several
                        // livelock leads can be traced from a single 13-min worldgen run.
                        // Cached; zero-overhead when unset.
                        {
                            static RT_SPECS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
                            let specs = RT_SPECS.get_or_init(|| {
                                std::env::var("JVMCRAFT_RETTRACE").ok()
                                    .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                                    .unwrap_or_default()
                            });
                            if !specs.is_empty() {
                                // Build the frame's "Class.method" once for all specs.
                                let cm = format!("{}.{}", frame.get_classname(), frame.get_method_name());
                                for (si, rt) in specs.iter().enumerate() {
                                    let matches = if let Some(paren) = rt.find('(') {
                                        cm == rt[..paren] && frame.get_method_type() == &rt[paren..]
                                    } else {
                                        cm == *rt
                                    };
                                    if matches {
                                        thread_local! { static RTN: std::cell::RefCell<Vec<u64>> = std::cell::RefCell::new(Vec::new()); }
                                        let n = RTN.with(|c| {
                                            let mut v = c.borrow_mut();
                                            if v.len() <= si { v.resize(si + 1, 0); }
                                            v[si] += 1; v[si]
                                        });
                                        let rv = ret_val.map(|s| s.0 as i64).unwrap_or(-1);
                                        if n <= 16 || n % 500 == 0 {
                                            eprintln!("[RETTRACE] {} call#{} returned {}", rt, n, rv);
                                        }
                                        break; // a frame matches at most one spec
                                    }
                                }
                            }
                        }
                        if frame.sync_obj_ref != 0 {
                            // ACC_SYNCHRONIZED method return: the returning thread owns
                            // the monitor by construction, so exit must succeed.
                            let sync_obj = frame.sync_obj_ref;
                            let owned = jvm.monitor_exit(sync_obj);
                            debug_assert!(owned, "synchronized-method monitorexit by non-owner");
                        }
                        jvm.frames.pop();
                        let restore_to = jvm.frames.last().map(|c| c.stack_end).unwrap_or(0);
                        jvm.arena.dealloc_to(restore_to);
                        jvm.assert_arena_invariant("cold return exit");
                        if let Some(val) = ret_val {
                            if !jvm.frames.is_empty() {
                                let caller = jvm.frames.last_mut().unwrap();
                                let ap = jvm.arena.as_mut_ptr();
                                unsafe { *ap.add(caller.stack_top) = val; }
                                caller.stack_top += 1;
                                if $cat2 {
                                    unsafe { *ap.add(caller.stack_top) = val; }
                                    caller.stack_top += 1;
                                }
                            }
                        }
                        if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                            return Ok(ret_val);
                        }
                        // Resident retarget (Step 4): we popped the callee and
                        // pushed the return value onto the caller's stack. The
                        // depth guard above already returned to the Rust caller
                        // when unwinding below min_frames, so here a caller frame
                        // exists — retarget to it and continue WITHOUT a 'run
                        // rebuild. (frame is dangling after the pop above; this
                        // is the first reassignment, so it's never read stale.)
                        reload_frame!();
                        continue 'dispatch;
                    }};
                }
                // Threaded fast path: run bytecodes as tail-calling handlers
                // with state in registers until one needs this loop (an
                // invoke, allocation, throw, armed safepoint, cache miss, …).
                // It returns with lpc at that (unexecuted) opcode and sp in
                // its pre-execution state; the match below then runs it.
                {
                    tctx.frame = frame as *mut frame::Frame;
                    tctx.cls = frame.class_ptr;
                    let ex = unsafe { threaded::enter(code.add(lpc), sp.ptr(), locals_base, &mut tctx) };
                    if ex.pc().is_null() {
                        // Frame state already written back by the handler.
                        match ex.sp() as usize {
                            threaded::EXIT_BREAK => break 'dispatch,
                            #[cfg(jit)]
                            threaded::EXIT_RETURNED => return Ok(tctx.result),
                            threaded::EXIT_INVOKE_SLOW => {
                                // Same as the invoke arms after their hot path
                                // declines (frame.pc rewound to the operand).
                                frame = unsafe { &mut *tctx.frame };
                                let jvm = unsafe { &mut *jvm_ptr };
                                let bci = frame.pc - 1;
                                frame.last_opcode_pc = bci;
                                let r = match unsafe { *frame.code_ptr.add(bci) } {
                                    0xb6 => jvm.exec_invokevirtual(),
                                    0xb8 => jvm.exec_invokestatic(),
                                    _ => jvm.exec_invokeinterface(),
                                };
                                match r {
                                    Some(v) => {
                                        if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                            return Ok(Some(v));
                                        }
                                    }
                                    None => { if jvm.has_pending() { break 'dispatch; } }
                                }
                                break 'dispatch;
                            }
                            _ => {
                                reload_frame!();
                                continue 'dispatch;
                            }
                        }
                    }
                    // Calls/returns inside threaded mode may have changed the
                    // top frame: always retarget to the one it stopped in. (Not
                    // a pointer compare: the frame stack reuses storage, so a
                    // return + call can leave a different method's frame at
                    // the same address.)
                    frame = unsafe { &mut *tctx.frame };
                    code = frame.code_ptr;
                    locals_base = unsafe { arena_ptr.add(frame.local_start) };
                    lpc = unsafe { ex.pc().offset_from(code) } as usize;
                    sp = hot_ops::Sp(ex.sp());
                }
                let pc = lpc;
                // The threaded loop may have rewritten it.
                let op = super::oopmap::bytecodes::java_code(unsafe { *code.add(pc) });
                lpc = pc + 1;

                // Counter is incremented at backward-branch sites, NOT per
                // opcode (see safepoint! macro below). Disassembly showed
                // the per-opcode `counter += 1; counter & 0xFFF` cost an
                // 8-byte memory store on every dispatch (~25% of dispatch
                // overhead on tight loops). HotSpot likewise inserts
                // safepoint polls only at backward branches and method
                // entries, never per opcode.
                //
                // safepoint!(N) bumps the counter by N and runs the
                // shutdown / progress-log check if `counter & 0xFFF == 0`.
                // Used by branch / call sites; the dispatch top does
                // nothing.

                match op {
                    // ═══ HOT: direct execution, no Result, just loop back (= CONTINUE) ═══
                    0x00 => {} // NOP
                    0x01 => sp = hot_ops::op_aconstnull(frame, arena_ptr, sp),
                    // iconst_m1..iconst_5 expanded to constant arms so the
                    // dispatch tail doesn't have to keep `op` live across the
                    // jump-table indirect branch (which forced a per-opcode
                    // `strb` spill of the opcode byte to the stack).
                    0x02 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, -1),
                    0x03 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 0),
                    0x04 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 1),
                    0x05 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 2),
                    0x06 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 3),
                    0x07 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 4),
                    0x08 => sp = hot_ops::op_iconst(frame, arena_ptr, sp, 5),
                    0x09 => sp = hot_ops::op_lconst(frame, arena_ptr, sp, 0),
                    0x0a => sp = hot_ops::op_lconst(frame, arena_ptr, sp, 1),
                    0x0b => sp = hot_ops::op_fconst(frame, arena_ptr, sp, 0.0),
                    0x0c => sp = hot_ops::op_fconst(frame, arena_ptr, sp, 1.0),
                    0x0d => sp = hot_ops::op_fconst(frame, arena_ptr, sp, 2.0),
                    0x0e => sp = hot_ops::op_dconst(frame, arena_ptr, sp, 0.0),
                    0x0f => sp = hot_ops::op_dconst(frame, arena_ptr, sp, 1.0),
                    // Arithmetic (infallible)
                    0x60 => sp = hot_ops::op_iadd(arena_ptr, sp),
                    0x61 => sp = hot_ops::op_ladd(arena_ptr, sp),
                    0x62 => sp = hot_ops::op_fadd(arena_ptr, sp),
                    0x63 => sp = hot_ops::op_dadd(arena_ptr, sp),
                    0x64 => sp = hot_ops::op_isub(arena_ptr, sp),
                    0x65 => sp = hot_ops::op_lsub(arena_ptr, sp),
                    0x66 => sp = hot_ops::op_fsub(arena_ptr, sp),
                    0x67 => sp = hot_ops::op_dsub(arena_ptr, sp),
                    0x68 => sp = hot_ops::op_imul(arena_ptr, sp),
                    0x69 => sp = hot_ops::op_lmul(arena_ptr, sp),
                    0x6a => sp = hot_ops::op_fmul(arena_ptr, sp),
                    0x6b => sp = hot_ops::op_dmul(arena_ptr, sp),
                    0x74 => sp = hot_ops::op_ineg(arena_ptr, sp),
                    0x75 => sp = hot_ops::op_lneg(arena_ptr, sp),
                    0x76 => sp = hot_ops::op_fneg(arena_ptr, sp),
                    0x77 => sp = hot_ops::op_dneg(arena_ptr, sp),
                    0x78 => sp = hot_ops::op_ishl(arena_ptr, sp),
                    0x79 => sp = hot_ops::op_lshl(arena_ptr, sp),
                    0x7a => sp = hot_ops::op_ishr(arena_ptr, sp),
                    0x7b => sp = hot_ops::op_lshr(arena_ptr, sp),
                    0x7c => sp = hot_ops::op_iushr(arena_ptr, sp),
                    0x7d => sp = hot_ops::op_lushr(arena_ptr, sp),
                    0x7e => sp = hot_ops::op_iand(arena_ptr, sp),
                    0x7f => sp = hot_ops::op_land(arena_ptr, sp),
                    0x80 => sp = hot_ops::op_ior(arena_ptr, sp),
                    0x81 => sp = hot_ops::op_lor(arena_ptr, sp),
                    0x82 => sp = hot_ops::op_ixor(arena_ptr, sp),
                    0x83 => sp = hot_ops::op_lxor(arena_ptr, sp),
                    // Stack ops
                    0x57 => { sp -= 1; }
                    0x58 => { sp -= 2; }
                    0x59 => sp = hot_ops::op_dup(frame, arena_ptr, sp),
                    0x5a => sp = hot_ops::op_dup_x1(arena_ptr, sp),
                    0x5b => sp = hot_ops::op_dup_x2(arena_ptr, sp),
                    0x5c => sp = hot_ops::op_dup2(arena_ptr, sp),
                    0x5d => sp = hot_ops::op_dup2_x1(arena_ptr, sp),
                    0x5e => sp = hot_ops::op_dup2_x2(arena_ptr, sp),
                    0x5f => sp = hot_ops::op_swap(arena_ptr, sp),
                    // Comparisons
                    0x94 => sp = hot_ops::op_lcmp(frame, arena_ptr, sp),
                    0x95 => sp = hot_ops::op_fcmp(arena_ptr, sp, false),
                    0x96 => sp = hot_ops::op_fcmp(arena_ptr, sp, true),
                    0x97 => sp = hot_ops::op_dcmp(frame, arena_ptr, sp, false),
                    0x98 => sp = hot_ops::op_dcmp(frame, arena_ptr, sp, true),
                    // Conversions
                    0x85 => sp = hot_ops::op_i2l(arena_ptr, sp),
                    0x86 => sp = hot_ops::op_i2f(arena_ptr, sp),
                    0x87 => sp = hot_ops::op_i2d(arena_ptr, sp),
                    0x88 => sp = hot_ops::op_l2i(frame, arena_ptr, sp),
                    0x89 => sp = hot_ops::op_l2f(frame, arena_ptr, sp),
                    0x8a => sp = hot_ops::op_l2d(frame, arena_ptr, sp),
                    0x8b => sp = hot_ops::op_f2i(arena_ptr, sp),
                    0x8c => sp = hot_ops::op_f2l(arena_ptr, sp),
                    0x8d => sp = hot_ops::op_f2d(arena_ptr, sp),
                    0x8e => sp = hot_ops::op_d2i(frame, arena_ptr, sp),
                    0x8f => sp = hot_ops::op_d2l(frame, arena_ptr, sp),
                    0x90 => sp = hot_ops::op_d2f(frame, arena_ptr, sp),
                    0x91 => sp = hot_ops::op_i2b(arena_ptr, sp),
                    0x92 => sp = hot_ops::op_i2c(arena_ptr, sp),
                    0x93 => sp = hot_ops::op_i2s(arena_ptr, sp),
                    0xc2 => {
                        let obj_ref = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        sp -= 1;
                        if obj_ref != 0 {
                            if let Some(monitor) = self.monitor_try_enter(obj_ref) {
                                frame.pc = lpc;
                                frame.stack_top = sp.index(arena_ptr);
                                self.monitor_enter_blocked(&monitor);
                                self.unwind_if_shut_down();
                            }
                        } else {
                            // JVMS §6.5.monitorenter: null objectref.
                            let jvm = unsafe { &mut *jvm_ptr };
                            throw!(jvm, "java/lang/NullPointerException");
                        }
                    }
                    0xc3 => {
                        let obj_ref = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        sp -= 1;
                        if obj_ref != 0 {
                            // JVMS §6.5.monitorexit: if the current thread is not the
                            // owner, throw IllegalMonitorStateException (rather than
                            // silently underflowing the recursion count and corrupting
                            // an unrelated thread's lock).
                            if !self.monitor_exit(obj_ref) {
                                let jvm = unsafe { &mut *jvm_ptr };
                                throw!(jvm, "java/lang/IllegalMonitorStateException");
                            }
                        } else {
                            // JVMS §6.5.monitorexit: null objectref.
                            let jvm = unsafe { &mut *jvm_ptr };
                            throw!(jvm, "java/lang/NullPointerException");
                        }
                    }
                    // BIPUSH / SIPUSH
                    0x10 => { let val = unsafe { *code.add(lpc) } as i8 as i32; lpc += 1; sp = hot_ops::push(frame, arena_ptr, sp, types::Slot::int(val)); }
                    0x11 => { let b1 = unsafe { *code.add(lpc) } as u16; let b2 = unsafe { *code.add(lpc+1) } as u16; lpc += 2; sp = hot_ops::push(frame, arena_ptr, sp, types::Slot::int(((b1 << 8) | b2) as i16 as i32)); }
                    0x14 => { // ldc2_w — hot inline
                        let idx = ((unsafe { *code.add(lpc) } as usize) << 8) | (unsafe { *code.add(lpc + 1) } as usize);
                        // CONSTANT_Dynamic (tag 17) of type J/D has no precomputed
                        // value: resolve it through its bootstrap method (cold).
                        if unsafe { &*frame.class_ptr }.constant_pool.tags[idx] == 17 {
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            jvm.cold_ldc2w_dynamic(pc);
                            if jvm.has_pending() { break 'dispatch; }
                            lpc = frame.pc;
                            reload_sp!();
                        } else {
                            lpc += 2;
                            let bits = unsafe { &*frame.class_ptr }.constant_pool.values[idx];
                            unsafe { *sp.ptr() = types::Slot(bits); }
                            sp += 2;
                        }
                    }
                    // Loads with operand
                    0x15 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; unsafe { *sp.ptr() = *locals_base.add(idx) }; sp += 1; }
                    0x16 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; unsafe { *sp.ptr() = *locals_base.add(idx) }; sp += 2; }
                    0x17 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_fload(frame, arena_ptr, sp, idx); }
                    0x18 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_dload(frame, arena_ptr, sp, idx); }
                    0x19 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_aload(frame, arena_ptr, sp, idx); }
                    // Load_n — constant arms (see iconst note: keeps `op` dead
                    // after the jump table, removing the per-opcode spill).
                    0x1a => { unsafe { *sp.ptr() = *locals_base }; sp += 1; }
                    0x1b => { unsafe { *sp.ptr() = *locals_base.add(1) }; sp += 1; }
                    0x1c => { unsafe { *sp.ptr() = *locals_base.add(2) }; sp += 1; }
                    0x1d => { unsafe { *sp.ptr() = *locals_base.add(3) }; sp += 1; }
                    0x1e => { unsafe { *sp.ptr() = *locals_base }; sp += 2; }
                    0x1f => { unsafe { *sp.ptr() = *locals_base.add(1) }; sp += 2; }
                    0x20 => { unsafe { *sp.ptr() = *locals_base.add(2) }; sp += 2; }
                    0x21 => { unsafe { *sp.ptr() = *locals_base.add(3) }; sp += 2; }
                    0x22 => sp = hot_ops::op_fload(frame, arena_ptr, sp, 0),
                    0x23 => sp = hot_ops::op_fload(frame, arena_ptr, sp, 1),
                    0x24 => sp = hot_ops::op_fload(frame, arena_ptr, sp, 2),
                    0x25 => sp = hot_ops::op_fload(frame, arena_ptr, sp, 3),
                    0x26 => sp = hot_ops::op_dload(frame, arena_ptr, sp, 0),
                    0x27 => sp = hot_ops::op_dload(frame, arena_ptr, sp, 1),
                    0x28 => sp = hot_ops::op_dload(frame, arena_ptr, sp, 2),
                    0x29 => sp = hot_ops::op_dload(frame, arena_ptr, sp, 3),
                    0x2a => sp = hot_ops::op_aload(frame, arena_ptr, sp, 0),
                    0x2b => sp = hot_ops::op_aload(frame, arena_ptr, sp, 1),
                    0x2c => sp = hot_ops::op_aload(frame, arena_ptr, sp, 2),
                    0x2d => sp = hot_ops::op_aload(frame, arena_ptr, sp, 3),
                    // Stores with operand
                    0x36 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp -= 1; unsafe { *locals_base.add(idx) = *sp.ptr() }; }
                    0x37 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp -= 2; unsafe { *locals_base.add(idx) = *sp.ptr() }; }
                    0x38 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_fstore(frame, arena_ptr, sp, idx); }
                    0x39 => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_dstore(frame, arena_ptr, sp, idx); }
                    0x3a => { let idx = unsafe { *code.add(lpc) } as usize; lpc += 1; sp = hot_ops::op_astore(frame, arena_ptr, sp, idx); }
                    // Store_n — constant arms (see iconst note).
                    0x3b => { sp -= 1; unsafe { *locals_base = *sp.ptr() }; }
                    0x3c => { sp -= 1; unsafe { *locals_base.add(1) = *sp.ptr() }; }
                    0x3d => { sp -= 1; unsafe { *locals_base.add(2) = *sp.ptr() }; }
                    0x3e => { sp -= 1; unsafe { *locals_base.add(3) = *sp.ptr() }; }
                    0x3f => { sp -= 2; unsafe { *locals_base = *sp.ptr() }; }
                    0x40 => { sp -= 2; unsafe { *locals_base.add(1) = *sp.ptr() }; }
                    0x41 => { sp -= 2; unsafe { *locals_base.add(2) = *sp.ptr() }; }
                    0x42 => { sp -= 2; unsafe { *locals_base.add(3) = *sp.ptr() }; }
                    0x43 => sp = hot_ops::op_fstore(frame, arena_ptr, sp, 0),
                    0x44 => sp = hot_ops::op_fstore(frame, arena_ptr, sp, 1),
                    0x45 => sp = hot_ops::op_fstore(frame, arena_ptr, sp, 2),
                    0x46 => sp = hot_ops::op_fstore(frame, arena_ptr, sp, 3),
                    0x47 => sp = hot_ops::op_dstore(frame, arena_ptr, sp, 0),
                    0x48 => sp = hot_ops::op_dstore(frame, arena_ptr, sp, 1),
                    0x49 => sp = hot_ops::op_dstore(frame, arena_ptr, sp, 2),
                    0x4a => sp = hot_ops::op_dstore(frame, arena_ptr, sp, 3),
                    0x4b => sp = hot_ops::op_astore(frame, arena_ptr, sp, 0),
                    0x4c => sp = hot_ops::op_astore(frame, arena_ptr, sp, 1),
                    0x4d => sp = hot_ops::op_astore(frame, arena_ptr, sp, 2),
                    0x4e => sp = hot_ops::op_astore(frame, arena_ptr, sp, 3),
                    // IINC
                    0x84 => { let idx = unsafe { *code.add(lpc) } as usize; let cnst = unsafe { *code.add(lpc+1) } as i8 as i32; lpc += 2; sp = hot_ops::op_iinc(frame, arena_ptr, sp, idx, cnst); }

                    // LDC — fully inline int/float fast path (no frame.pc
                    // round-trip). The old path stored lpc→frame.pc, called
                    // hot_ldc (which re-read frame.pc), then reloaded
                    // frame.pc→lpc — a full PC round-trip through memory on
                    // every ldc, even though ldc of an int constant should be
                    // as cheap as iconst. Inline the Integer(3)/Float(4) cases
                    // directly off lpc; fall to the cold path only for
                    // String/Class/MethodHandle constants.
                    0x12 => {
                        let index = unsafe { *code.add(lpc) } as usize;
                        let cf = frame.class_ptr;
                        let mut handled = false;
                        if !cf.is_null() {
                            let cls = unsafe { &*cf };
                            let tag = cls.constant_pool.tags[index];
                            if tag == 3 || tag == 4 { // Integer | Float
                                let raw = cls.constant_pool.values[index] as u32;
                                unsafe { hot_ops::arena_write_slot(arena_ptr, sp, types::Slot(raw as u64)); }
                                sp += 1;
                                lpc += 1;
                                handled = true;
                            }
                        }
                        if !handled {
                            let jvm = unsafe { &mut *jvm_ptr };
                            frame.pc = lpc;
                            sync_sp!(); // SP-PIN: hot_ldc/cold_ldc push via frame.stack_top
                            if !jvm.hot_ldc(frame, arena_ptr, code) {
                                frame.pc -= 1;
                                jvm.cold_ldc(pc, min_frames);
                                if jvm.has_pending() { break 'dispatch; }
                                break 'dispatch;
                            }
                            lpc = frame.pc;
                            reload_sp!();
                        }
                    }
                    // Branches — use lpc directly, no frame.pc store on hot path.
                    // safepoint!(8) fires only on backward branches (loops);
                    // forward branches don't need it because they don't loop.
                    // if<cond> (compare int-with-zero) — constant arms so `op`
                    // is dead after the jump table (no spill). `$cmp` is the
                    // boolean test against zero.
                    0x99 => { if_zero!(pc, ==); }
                    0x9a => { if_zero!(pc, !=); }
                    0x9b => { if_zero!(pc, <); }
                    0x9c => { if_zero!(pc, >=); }
                    0x9d => { if_zero!(pc, >); }
                    0x9e => { if_zero!(pc, <=); }
                    // if_icmp<cond> (compare two ints) — constant arms.
                    0x9f => { if_icmp!(pc, ==); }
                    0xa0 => { if_icmp!(pc, !=); }
                    0xa1 => { if_icmp!(pc, <); }
                    0xa2 => { if_icmp!(pc, >=); }
                    0xa3 => { if_icmp!(pc, >); }
                    0xa4 => { if_icmp!(pc, <=); }
                    0xa5 => {
                        let b = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        let a = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 2) };
                        // LOCATOR (JVMCRAFT_GC_PUTFIELD_GUARD=1): an if_acmp operand
                        // outside the current arena is a stale post-GC ref being
                        // COMPARED (the reuse `?` aliasing: a stale addr compared by
                        // identity, never dereferenced). Name the frame/bci.
                        if super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed) {
                            let jvm = unsafe { &mut *jvm_ptr };
                            for (v, which) in [(a, "a"), (b, "b")] {
                                if v != 0 && !vm!(jvm, heap).arena_contains(v as usize) {
                                    panic!("[ACMP_STALE] if_acmpeq operand {} = {:#x} OUTSIDE \
                                        current arena (stale post-GC ref compared by identity) \
                                        in {}.{}{} pc={} — reuse `?` aliasing site.",
                                        which, v, frame.get_classname(), frame.get_method_name(),
                                        frame.get_method_type(), pc);
                                }
                            }
                        }
                        sp -= 2;
                        let hi = unsafe { *code.add(pc + 1) } as u16;
                        let lo = unsafe { *code.add(pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = pc + 3;
                        if a == b {
                            lpc = (pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }
                    0xa6 => {
                        let b = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        let a = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 2) };
                        sp -= 2;
                        let hi = unsafe { *code.add(pc + 1) } as u16;
                        let lo = unsafe { *code.add(pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = pc + 3;
                        if a != b {
                            lpc = (pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }
                    0xa7 => { // goto
                        let hi = unsafe { *code.add(pc + 1) } as u16;
                        let lo = unsafe { *code.add(pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = (pc as i32 + offset as i32) as usize;
                        // Backward goto is a loop back-edge — must poll the
                        // safepoint, else a `while(true){...}` / CAS-spin loop
                        // never reaches a poll and would hang an STW GC forever.
                        if offset < 0 { safepoint!(8); }
                    }
                    0xc6 => { // ifnull
                        let val = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        sp -= 1;
                        let hi = unsafe { *code.add(pc + 1) } as u16;
                        let lo = unsafe { *code.add(pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = pc + 3;
                        if val == 0 {
                            lpc = (pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }
                    0xc7 => { // ifnonnull
                        let val = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                        sp -= 1;
                        let hi = unsafe { *code.add(pc + 1) } as u16;
                        let lo = unsafe { *code.add(pc + 2) } as u16;
                        let offset = ((hi << 8) | lo) as i16;
                        lpc = pc + 3;
                        if val != 0 {
                            lpc = (pc as i32 + offset as i32) as usize;
                            if offset < 0 { safepoint!(8); }
                        }
                    }
                    0xc8 => { // goto_w
                        let b1 = unsafe { *code.add(lpc) } as i32;
                        let b2 = unsafe { *code.add(lpc + 1) } as i32;
                        let b3 = unsafe { *code.add(lpc + 2) } as i32;
                        let b4 = unsafe { *code.add(lpc + 3) } as i32;
                        let target = (pc as i32 + ((b1 << 24) | (b2 << 16) | (b3 << 8) | b4)) as usize;
                        if target < pc { safepoint!(8); }
                        lpc = target;
                    }
                    // tableswitch / lookupswitch — sync frame.pc and use existing impl.
                    // Poll on a backward branch (switch-driven loop back-edge).
                    0xaa => { frame.pc = lpc; sync_sp!(); JavaThread::hot_tableswitch(frame, arena_ptr, code, pc); let t = frame.pc; lpc = t; reload_sp!(); if t < pc { safepoint!(8); } }
                    0xab => { frame.pc = lpc; sync_sp!(); JavaThread::hot_lookupswitch(frame, arena_ptr, code, pc); let t = frame.pc; lpc = t; reload_sp!(); if t < pc { safepoint!(8); } }

                    // ═══ Array load/store + arraylength — HOT arm ═══
                    // These were previously in the cold `_ =>` arm, paying a
                    // double `match op` + a `frame.pc = lpc` writeback on every
                    // access. Profiling a pure int[] bubble sort (ProfSort)
                    // showed ~3 array ops/iteration all taking that cold detour
                    // — the dominant non-arithmetic dispatch cost. The handlers
                    // are 1-byte opcodes that take `pc` only for error messages
                    // and never read `frame.pc`, so they're safe in the hot arm
                    // (no pc sync needed). On a Java exception they set
                    // pending_exception and break, exactly as in the cold arm.
                    0x2e => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_iaload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x2f => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_laload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x30 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_faload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x31 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_daload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x32 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_aaload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x33 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_baload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x34 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_caload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x35 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_saload(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x4f => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_iastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x50 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_lastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x51 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_fastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x52 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_dastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x53 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_aastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x54 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_bastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x55 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_castore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0x56 => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_sastore(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }
                    0xbe => { let jvm = unsafe { &mut *jvm_ptr }; sync_sp!(); frame.pc = lpc; jvm.hot_arraylength(frame, arena_ptr, pc, min_frames); if jvm.has_pending() { break 'dispatch; } reload_sp!(); }

                    // Invoke family — HOT arms. Unlike getfield, the frame.pc=lpc
                    // + sync_sp! are MANDATORY (return addr + the callee reads its
                    // args off the operand stack), so the only saving is the second
                    // `match op` indirect branch (~-2% on invoke-heavy loops). Kept
                    // in the hot arm both for that and to keep the hot/cold split
                    // coherent (all calls in one place). new(0xbb..=0xbd,0xc5) too:
                    // <clinit> can push a frame + re-enter dispatch, so it needs the
                    // same mandatory spill.
                    0xb6 => {
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        if jvm.hot_invokevirtual(frame, code) {
                            // A native dispatched inline via the IC fast path
                            // (e.g. Object.wait0) can set a pending exception yet
                            // still report "handled". Check before resuming —
                            // otherwise the throw is deferred and execution
                            // continues past the invoke, popping frames and
                            // corrupting the operand stack before the exception
                            // finally surfaces in an unrelated frame.
                            if jvm.has_pending() { break 'dispatch; }
                            reload_frame!();
                            continue 'dispatch;
                        }
                        if jvm.has_pending() { break 'dispatch; }
                        frame.pc -= 2;
                        frame.last_opcode_pc = pc;
                        match jvm.exec_invokevirtual() {
                            Some(v) => {
                                if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                    return Ok(Some(v));
                                }
                            }
                            None => { if jvm.has_pending() { break 'dispatch; } }
                        }
                        break 'dispatch;
                    }
                    0xb7 => {
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        match jvm.exec_invokespecial() {
                            Some(v) => {
                                if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                    return Ok(Some(v));
                                }
                            }
                            None => { if jvm.has_pending() { break 'dispatch; } }
                        }
                        break 'dispatch;
                    }
                    0xb8 => {
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        if jvm.hot_invokestatic(frame, code) {
                            // A native can set a pending exception yet
                            // report "handled" (as for 0xb6/0xb9).
                            if jvm.has_pending() { break 'dispatch; }
                            reload_frame!();
                            continue 'dispatch;
                        }
                        if jvm.has_pending() { break 'dispatch; }
                        frame.pc -= 2;
                        frame.last_opcode_pc = pc;
                        match jvm.exec_invokestatic() {
                            Some(v) => {
                                if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                    return Ok(Some(v));
                                }
                            }
                            None => { if jvm.has_pending() { break 'dispatch; } }
                        }
                        break 'dispatch;
                    }
                    0xb9 => {
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        if jvm.hot_invokeinterface(frame, code) {
                            // Same inline-native-throw guard as 0xb6: a native
                            // dispatched via the IC can set a pending exception
                            // yet report "handled".
                            if jvm.has_pending() { break 'dispatch; }
                            reload_frame!();
                            continue 'dispatch;
                        }
                        if jvm.has_pending() { break 'dispatch; }
                        frame.pc -= 4;
                        frame.last_opcode_pc = pc;
                        match jvm.exec_invokeinterface() {
                            Some(v) => {
                                if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                    return Ok(Some(v));
                                }
                            }
                            None => { if jvm.has_pending() { break 'dispatch; } }
                        }
                        break 'dispatch;
                    }
                    // Allocation (new, newarray, anewarray, multianewarray)
                    0xbb..=0xbd | 0xc5 => {
                        // GC SAFEPOINT POLL — at the allocation bytecode BOUNDARY,
                        // BEFORE any operand is consumed or the result pushed. This
                        // is the only instant the operand stack matches the precise
                        // oop map at this bci: the allocation's operands (e.g. the
                        // newarray count) are present as the map describes them and
                        // the result ref is absent. Polling INSIDE the allocator
                        // (the old `tlab_alloc` poll) parked mid-bytecode — count
                        // already popped, result not yet pushed — so the stack
                        // matched NO bci's map; the map at the advanced pc then
                        // labeled the not-yet-pushed result slot a reference, and a
                        // MOVING collector "evacuated" that stale/primitive value,
                        // corrupting it (→ getChars/memmove/fxhash SIGSEGV under
                        // copygc). 1:1 with HotSpot, which polls allocation at the
                        // bytecode with bcp at the opcode and the stack in entry
                        // state. `frame.pc = pc` (the opcode bci) is what the oop
                        // map keys on; we restore `frame.pc = lpc` (operand bci)
                        // afterwards for exec_* to read their operand bytes.
                        {
                            frame.pc = pc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            if vm_direct!(jvm, world).poll_armed() { jvm.safepoint_in_interpreter(); }
                            // Handshake async exception: thrown at this
                            // allocation bytecode, before it executes.
                            if jvm.async_exception.0 != 0 && jvm.pending_exception.is_none() {
                                frame.pc = pc + 1;
                                jvm.take_async_exception();
                                break 'dispatch;
                            }
                        }
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        match op {
                            0xbb => { jvm.exec_new(); },
                            0xbc => { jvm.exec_newarray(); },
                            0xbd => { jvm.exec_anewarray(); },
                            _ => { jvm.exec_multianewarray(); },
                        };
                        if jvm.has_pending() { break 'dispatch; }
                        break 'dispatch;
                    }

                    // Getfield — HOT arm (promoted out of the cold _=> block to
                    // avoid the double-dispatch: the cold path re-runs `match op`
                    // after a frame.pc=lpc writeback + sync_sp!). IC-hit fast path
                    // uses lpc/sp directly; only the IC-miss + NPE paths spill.
                    // Bit-identical to the old cold arm: the NPE throw! fires with
                    // lpc still = pc+1 (lpc is advanced only AFTER the null check),
                    // matching the cold block which never advanced lpc in-arm.
                    0xb4 => {
                        let hi = unsafe { *code.add(lpc) } as u16;
                        let lo = unsafe { *code.add(lpc + 1) } as u16;
                        let index = (hi << 8) | lo;
                        let class_ptr = frame.class_ptr;
                        let entry = if !class_ptr.is_null() {
                            let cls = unsafe { &*class_ptr };
                            cls.resolved_fields.get(index as usize).and_then(|c| c.get())
                        } else {
                            None
                        };
                        if let Some(e) = entry {
                            let obj_ref = unsafe { hot_ops::arena_read_ref(arena_ptr, sp - 1) };
                            if obj_ref == 0 {
                                let jvm = unsafe { &mut *jvm_ptr };
                                throw!(jvm, "java/lang/NullPointerException");
                            }
                            // LOCATOR (JVMCRAFT_GC_PUTFIELD_GUARD=1): a getfield
                            // receiver pointing OUTSIDE the current arena is a stale
                            // post-GC ref (the `?` reads a field of a moved-away
                            // object). Name the frame/bci before the read faults.
                            if super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed) {
                                let jvm = unsafe { &mut *jvm_ptr };
                                if !vm!(jvm, heap).arena_contains(obj_ref as usize) {
                                    panic!("[GETFIELD_STALE_RECV] getfield receiver {:#x} OUTSIDE \
                                        current arena (stale post-GC ref) in {}.{}{} pc={} \
                                        field_offset={} — operand-stack receiver not updated by the \
                                        evacuator (missed root).",
                                        obj_ref, frame.get_classname(), frame.get_method_name(),
                                        frame.get_method_type(), pc, e.field.offset());
                                }
                            }
                            lpc += 2;
                            let val = unsafe { e.load(obj_ref) };
                            unsafe { hot_ops::arena_write_slot(arena_ptr, sp - 1, val); }
                            if e.field.is_wide() {
                                unsafe { hot_ops::arena_write_slot(arena_ptr, sp, val); }
                                sp += 1;
                            }
                        } else {
                            // IC miss → cold exec_getfield. It reads the ju2 from
                            // frame.pc (= pc+1), so spill lpc/sp first.
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            frame.last_opcode_pc = pc;
                            match jvm.exec_getfield() {
                                Some(v) => {
                                    if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                        return Ok(Some(v));
                                    }
                                }
                                None => { if jvm.has_pending() { break 'dispatch; } }
                            }
                            break 'dispatch;
                        }
                    }
                    // Putfield — HOT arm (see getfield note above). Stack layout is
                    // [..., obj_ref, value(1|2 slots)]; pop value then obj_ref.
                    0xb5 => {
                        let hi = unsafe { *code.add(lpc) } as u16;
                        let lo = unsafe { *code.add(lpc + 1) } as u16;
                        let index = (hi << 8) | lo;
                        let class_ptr = frame.class_ptr;
                        let entry = if !class_ptr.is_null() {
                            let cls = unsafe { &*class_ptr };
                            cls.resolved_fields.get(index as usize).and_then(|c| c.get())
                        } else {
                            None
                        };
                        if let Some(e) = entry {
                            let (value, obj_slot) = if e.field.is_wide() {
                                (unsafe { hot_ops::arena_read_slot(arena_ptr, sp - 2) }, sp - 3)
                            } else {
                                (unsafe { hot_ops::arena_read_slot(arena_ptr, sp - 1) }, sp - 2)
                            };
                            let obj_ref = unsafe { hot_ops::arena_read_ref(arena_ptr, obj_slot) };
                            if obj_ref == 0 {
                                let jvm = unsafe { &mut *jvm_ptr };
                                throw!(jvm, "java/lang/NullPointerException");
                            }
                            // LOCATOR (JVMCRAFT_GC_PUTFIELD_GUARD=1, use with GC_STRESS
                            // + COPYGC_MPROTECT): a putfield receiver on the operand
                            // stack that points OUTSIDE the current arena is a stale
                            // ref the collector didn't update — the reuse survivor.
                            // Panic here naming the frame/bci that holds it, BEFORE the
                            // write faults on guard-paged memory, so the culprit method
                            // is named deterministically. Same StressGC-locator method
                            // that pinned the TLAB bug. Zero-cost unless the flag is set.
                            if super::arena::PUTFIELD_GUARD.load(std::sync::atomic::Ordering::Relaxed) {
                                let jvm = unsafe { &mut *jvm_ptr };
                                if !vm!(jvm, heap).arena_contains(obj_ref as usize) {
                                    // Walk EVERY frame and report which slots hold the
                                    // same stale obj_ref — this disambiguates where the
                                    // stale receiver ORIGINATED (a caller frame holding
                                    // it in a local / on its operand stack) vs. only the
                                    // leaf putfield. Names each frame's method/pc and the
                                    // exact local/stack index carrying the bad ref.
                                    let jvm2 = unsafe { &mut *jvm_ptr };
                                    let bad = obj_ref;
                                    let buf = jvm2.arena.buf();
                                    let mut trace = String::new();
                                    for (fi, f) in jvm2.frames.iter().enumerate() {
                                        let mut hits = Vec::new();
                                        for li in 0..f.local_len {
                                            let idx = f.local_start + li;
                                            if idx < buf.len() && buf[idx].0 == bad { hits.push(format!("local[{}]", li)); }
                                        }
                                        let depth = f.stack_top.saturating_sub(f.stack_start);
                                        for si in 0..depth {
                                            let idx = f.stack_start + si;
                                            if idx < buf.len() && buf[idx].0 == bad { hits.push(format!("stack[{}]", si)); }
                                        }
                                        trace.push_str(&format!("\n  #{} {}.{}{} pc={} [local_start={} local_len={} stack_start={} stack_top={}]{}",
                                            fi, f.get_classname(), f.get_method_name(), f.get_method_type(),
                                            f.pc, f.local_start, f.local_len, f.stack_start, f.stack_top,
                                            if hits.is_empty() { String::new() } else { format!("  HOLDS bad ref @ {}", hits.join(",")) }));
                                    }
                                    panic!("[PUTFIELD_STALE_RECV] putfield receiver {:#x} is \
                                        OUTSIDE the current arena (stale post-GC ref) in {}.{}{} \
                                        pc={} field_offset={} — an operand-stack/local slot holding \
                                        this receiver was not updated by the evacuator (missed \
                                        root). Full frame stack (frames holding the bad ref are the \
                                        missed-root sites):{}",
                                        obj_ref, frame.get_classname(), frame.get_method_name(),
                                        frame.get_method_type(), pc, e.field.offset(), trace);
                                }
                            }
                            lpc += 2;
                            sp = obj_slot; // pop value + obj_ref
                            unsafe { e.store(obj_ref, value); }
                        } else {
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            frame.last_opcode_pc = pc;
                            match jvm.exec_putfield() {
                                Some(v) => {
                                    if jvm.frames.len() < min_frames || jvm.frames.is_empty() {
                                        return Ok(Some(v));
                                    }
                                }
                                None => { if jvm.has_pending() { break 'dispatch; } }
                            }
                            break 'dispatch;
                        }
                    }
                    // Getstatic — HOT arm (getfield-class: the IC-hit fast path
                    // pushes no frame, so frame.pc=lpc + sync_sp! is pure waste on
                    // a hit — operate on lpc/sp inline, spill only on the cold miss).
                    0xb2 => {
                        let hi = unsafe { *code.add(lpc) } as u16;
                        let lo = unsafe { *code.add(lpc + 1) } as u16;
                        let index = (hi << 8) | lo;
                        let class_ptr = frame.class_ptr;
                        let entry = if !class_ptr.is_null() {
                            let cls = unsafe { &*class_ptr };
                            cls.resolved_statics.get(index as usize).and_then(|ao| ao.get())
                        } else {
                            None
                        };
                        if let Some(e) = entry {
                            lpc += 2;
                            let slot = e.load();
                            unsafe { hot_ops::arena_write_slot(arena_ptr, sp, slot); }
                            sp += 1;
                            if e.tos_state.is_wide() {
                                unsafe { hot_ops::arena_write_slot(arena_ptr, sp, slot); }
                                sp += 1;
                            }
                        } else {
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            jvm.cold_getstatic(pc, min_frames);
                            if jvm.has_pending() { break 'dispatch; }
                            break 'dispatch;
                        }
                    }
                    // Putstatic — HOT arm (getfield-class, see getstatic).
                    0xb3 => {
                        let hi = unsafe { *code.add(lpc) } as u16;
                        let lo = unsafe { *code.add(lpc + 1) } as u16;
                        let index = (hi << 8) | lo;
                        let class_ptr = frame.class_ptr;
                        let entry = if !class_ptr.is_null() {
                            let cls = unsafe { &*class_ptr };
                            cls.resolved_statics.get(index as usize).and_then(|ao| ao.get())
                        } else {
                            None
                        };
                        if let Some(e) = entry {
                            lpc += 2;
                            let value = if e.tos_state.is_wide() {
                                sp -= 2;
                                unsafe { hot_ops::arena_read_slot(arena_ptr, sp) }
                            } else {
                                sp -= 1;
                                unsafe { hot_ops::arena_read_slot(arena_ptr, sp) }
                            };
                            e.store(value);
                        } else {
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            jvm.cold_putstatic(pc, min_frames);
                            if jvm.has_pending() { break 'dispatch; }
                            break 'dispatch;
                        }
                    }
                    // Instanceof — HOT arm (getfield-class: null result + resolved-
                    // klass subtype check push no frame; spill only on the cold
                    // miss = unresolved target or array receiver).
                    0xc1 => {
                        let hi = unsafe { *code.add(lpc) } as u16;
                        let lo = unsafe { *code.add(lpc + 1) } as u16;
                        let index = (hi << 8) | lo;
                        let obj_ref = unsafe { hot_ops::arena_read_slot(arena_ptr, sp - 1) };
                        if obj_ref.is_null() {
                            lpc += 2;
                            unsafe { hot_ops::arena_write_slot(arena_ptr, sp - 1, types::Slot::int(0)); }
                        } else {
                            // Resolved-instanceof fast path (HotSpot's quickened
                            // _instanceof): target klass for this CP index is
                            // constant; if cached and receiver is a plain object,
                            // do the ptr-based two-tier subtype check inline.
                            let caller_ptr = frame.class_ptr;
                            let mut handled = false;
                            if !caller_ptr.is_null() {
                                let jvm = unsafe { &mut *jvm_ptr };
                                let caller = unsafe { &*caller_ptr };
                                if let Some(target_ptr) = caller.resolved_klass(index as usize) {
                                    let recv_klass = vm!(jvm, heap).obj_klass(obj_ref.as_ref());
                                    if !recv_klass.is_null() && !unsafe { &*recv_klass }.is_array_klass {
                                        let target = unsafe { &*target_ptr };
                                        if let Some(td) = target.super_depth_if_built() {
                                            let recv = unsafe { &*recv_klass };
                                            let res = if recv.is_subtype_of(target_ptr, td) { 1 } else { 0 };
                                            unsafe { hot_ops::arena_write_slot(arena_ptr, sp - 1, types::Slot::int(res)); }
                                            lpc += 2;
                                            handled = true;
                                        }
                                    }
                                }
                            }
                            if !handled {
                                frame.pc = lpc;
                                sync_sp!();
                                let jvm = unsafe { &mut *jvm_ptr };
                                jvm.cold_instanceof(pc, min_frames);
                                if jvm.has_pending() { break 'dispatch; }
                                break 'dispatch;
                            }
                        }
                    }
                    // Checkcast — HOT arm. Only the null case is a true no-op hit
                    // (push nothing, advance); every non-null cast goes cold (the
                    // type check + possible CCE live in exec_checkcast). So this is
                    // a relocation (saves the second match) + an inline null skip.
                    0xc0 => {
                        let obj_ref = unsafe { hot_ops::arena_read_slot(arena_ptr, sp - 1) };
                        if obj_ref.is_null() {
                            lpc += 2;
                        } else {
                            frame.pc = lpc;
                            sync_sp!();
                            let jvm = unsafe { &mut *jvm_ptr };
                            jvm.cold_checkcast(pc, min_frames);
                            if jvm.has_pending() { break 'dispatch; }
                            break 'dispatch;
                        }
                    }

                    // ═══ COLD: sync lpc → frame.pc, then execute ═══
                    _ => {
                    frame.pc = lpc;
                    sync_sp!(); // SP-PIN: spill sp → frame.stack_top before cold ops
                    match op {

                    // LDC_W — hot path or cold fallback
                    0x13 => {
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        if !jvm.hot_ldcw(frame, arena_ptr, code) {
                            frame.pc -= 2;
                            jvm.cold_ldcw(pc, min_frames);
                            if jvm.has_pending() { break 'dispatch; }
                        }
                    }
                    // LDC2_W
                    // (Array load/store opcodes moved to the HOT arm above.)
                    // Div/rem — int/long throw ArithmeticException on /0, float/double never throw
                    // Div/rem — int/long can throw, float/double never throw (IEEE 754)
                    0x6c | 0x6d | 0x70 | 0x71 => {
                        let ok = match op {
                            0x6c => JavaThread::hot_idiv(frame, arena_ptr),
                            0x6d => JavaThread::hot_ldiv(frame, arena_ptr),
                            0x70 => JavaThread::hot_irem(frame, arena_ptr),
                            _    => JavaThread::hot_lrem(frame, arena_ptr),
                        };
                        if !ok {
                            let jvm = unsafe { &mut *jvm_ptr };
                            let exc = jvm.alloc_exception_msg("java/lang/ArithmeticException", "/ by zero");
                            jvm.pending_exception = Some(exc.0);
                            break 'dispatch;
                        }
                    }
                    0x6e => JavaThread::hot_fdiv(frame, arena_ptr),
                    0x6f => JavaThread::hot_ddiv(frame, arena_ptr),
                    // SP-PIN: these are in the COLD block, where the canonical
                    // stack-top is frame.stack_top (sync_sp! ran at entry, and
                    // reload_sp! at exit clobbers the local sp). op_frem/op_drem
                    // are sp-threaded helpers, so thread frame.stack_top through
                    // them and write the result back — otherwise reload_sp! loses
                    // the pop (drift, the BenchWorldGen segfault).
                    0x72 => { let ns = hot_ops::op_frem(arena_ptr, hot_ops::Sp::at(arena_ptr, frame.stack_top)); frame.stack_top = ns.index(arena_ptr); }
                    0x73 => { let ns = hot_ops::op_drem(arena_ptr, hot_ops::Sp::at(arena_ptr, frame.stack_top)); frame.stack_top = ns.index(arena_ptr); }
                    // Returns — constant arms so `op` is dead after the jump
                    // table (no spill on the shared dispatch tail). `$slots`
                    // is the number of stack slots the return value occupies
                    // (0 = void, 1 = i/f/a, 2 = l/d cat2).
                    0xac => {                                // ireturn
                        unsafe {
                            let top = &mut *sp.ptr().sub(1);
                            *top = types::Slot::int(frame.narrow(top.as_int()));
                        }
                        do_return!(pc, 1, false);
                    }
                    0xad => { do_return!(pc, 2, true);  }   // lreturn
                    0xae => { do_return!(pc, 1, false); }   // freturn
                    0xaf => { do_return!(pc, 2, true);  }   // dreturn
                    0xb0 => { do_return!(pc, 1, false); }   // areturn
                    0xb1 => {                                // return (void)
                        // SAFETY: the bytecode, and the receiver of Object's constructor.
                        if unsafe { *code.add(pc) == fast::RETURN_REGISTER_FINALIZER && has_finalizer((*locals_base).as_ref()) } {
                            let jvm = unsafe { &mut *jvm_ptr };
                            frame.pc = lpc;
                            frame.last_opcode_pc = pc;
                            if let Err(e) = jvm.register_finalizer(unsafe { (*locals_base).as_ref() }) {
                                let exc = jvm.report_to_exception(&e);
                                jvm.pending_exception = Some(exc.0);
                            }
                            if jvm.has_pending() { break 'dispatch; }
                            frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut frame::Frame) };
                            reload_sp!();
                        }
                        do_return!(pc, 0, false);
                    }
                    // (Getstatic/Putstatic/Getfield/Putfield/Invoke*/new/checkcast/
                    //  instanceof promoted to the HOT arm above.)
                    // Invokedynamic (rare — kept cold)
                    0xba => {
                        // Sync frame.pc = lpc AND stack_top = sp before dispatching:
                        // exec_invokedynamic runs the bootstrap method (nested frames,
                        // allocation, GC). If a cross-thread GC walks THIS caller
                        // frame via jt_ptr while the bootstrap runs, it reads
                        // frame.pc to compute the precise oop map — a STALE pc (the
                        // register-pinned lpc not written back) makes the map cover
                        // the wrong bci and miss this frame's live operands/locals,
                        // leaving them dangling after evacuation (the invokedynamic
                        // read-after-free: exec_checkcast / virtual_ic_dispatch on a
                        // moved-but-not-updated receiver). invokevirtual (0xb6) and
                        // the other invokes already do this; invokedynamic didn't.
                        frame.pc = lpc;
                        sync_sp!();
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        jvm.exec_invokedynamic();
                        break 'dispatch;
                    }
                    // (Arraylength moved to the HOT arm above.)
                    // Athrow
                    0xbf => {
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        jvm.exec_athrow();
                        break 'dispatch;
                    }
                    // (Checkcast/Instanceof promoted to the HOT arm above.)
                    // Wide
                    0xc4 => {
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        jvm.cold_wide(pc, min_frames);
                        if jvm.has_pending() { break 'dispatch; }
                        break 'dispatch;
                    }
                    // Unknown
                    _ => {
                        let jvm = unsafe { &mut *jvm_ptr };
                        frame.last_opcode_pc = pc;
                        let msg = format!(
                            "NotImplemented opcode 0x{:02x} in {}.{}",
                            op,
                            jvm.frames.last().unwrap().get_classname(),
                            jvm.frames.last().unwrap().get_method_name()
                        );
                        jvm.pending_exception = Some(jvm.alloc_exception_msg("java/lang/InternalError", &msg).0);
                        break 'dispatch;
                    }
                    } // close inner cold match
                    lpc = frame.pc; // sync back after cold op may have changed frame.pc
                    reload_sp!(); // SP-PIN: refresh sp from frame.stack_top after cold op
                    } // close _ => cold block
                } // close outer match op
            } // close 'dispatch loop

            // ═══ "handle_exception:" — check pending, find handler or unwind ═══
            if let Some(exc_ref) = self.take_pending() {
                match self.handle_java_exception(exc_ref, min_frames) {
                    Ok(Some(_)) => {} // handler found — continue 'run
                    Ok(None) => {
                        // Unhandled at this level — put exception back for caller
                        self.pending_exception = Some(exc_ref);
                        return Ok(None);
                    }
                    Err(e) => return Err(e),
                }
            }
            // ═══ Fall through = "goto run" (continue 'run — reload frame) ═══
        }
    }
}

#[cfg(test)]
mod tests {
    use super::JavaThread;

    #[test]
    fn test_parse_argument_stack_slots_primitives() {
        assert_eq!(JavaThread::parse_argument_stack_slots("()V"), 0);
        assert_eq!(JavaThread::parse_argument_stack_slots("(I)V"), 1);
        assert_eq!(JavaThread::parse_argument_stack_slots("(II)V"), 2);
        assert_eq!(JavaThread::parse_argument_stack_slots("(J)V"), 2);
        assert_eq!(JavaThread::parse_argument_stack_slots("(D)V"), 2);
        assert_eq!(JavaThread::parse_argument_stack_slots("(IJD)V"), 5); // 1 + 2 + 2
        assert_eq!(JavaThread::parse_argument_stack_slots("(BISC)V"), 4);
        assert_eq!(JavaThread::parse_argument_stack_slots("(F)V"), 1);
        assert_eq!(JavaThread::parse_argument_stack_slots("(Z)V"), 1);
    }

    #[test]
    fn test_parse_argument_stack_slots_objects() {
        assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/String;)V"), 1);
        assert_eq!(
            JavaThread::parse_argument_stack_slots("(Ljava/lang/Object;Ljava/lang/Object;)V"),
            2
        );
        assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/Object;I)V"), 2);
        assert_eq!(
            JavaThread::parse_argument_stack_slots("(ILjava/lang/Object;J)V"),
            4
        ); // 1 + 1 + 2
    }

    #[test]
    fn test_parse_argument_stack_slots_arrays() {
        assert_eq!(JavaThread::parse_argument_stack_slots("([I)V"), 1);
        assert_eq!(JavaThread::parse_argument_stack_slots("([J)V"), 1); // array of long is still 1 slot
        assert_eq!(JavaThread::parse_argument_stack_slots("([D)V"), 1); // array of double is still 1 slot
        assert_eq!(JavaThread::parse_argument_stack_slots("([Ljava/lang/String;)V"), 1);
        assert_eq!(JavaThread::parse_argument_stack_slots("([[I)V"), 1); // 2D array
        assert_eq!(
            JavaThread::parse_argument_stack_slots("([[Ljava/lang/Object;)V"),
            1
        );
        assert_eq!(JavaThread::parse_argument_stack_slots("([J[IJ)I"), 4); // [J=1, [I=1, J=2
    }

    #[test]
    fn test_parse_argument_stack_slots_mixed() {
        // ProcessImpl.<init> style: (Object,Object,Object,I) = 4
        assert_eq!(
            JavaThread::parse_argument_stack_slots(
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;I)Ljava/lang/Object;"
            ),
            4
        );
        // ZoneInfoFile.getStandardOffset: ([J[IJ)I = 1+1+2 = 4
        assert_eq!(JavaThread::parse_argument_stack_slots("([J[IJ)I"), 4);
        // Complex: (Ljava/lang/String;[BIILjava/security/ProtectionDomain;ZILjava/lang/Object;)Ljava/lang/Class;
        assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/String;[BIILjava/security/ProtectionDomain;ZILjava/lang/Object;)Ljava/lang/Class;"), 8);
    }
}
