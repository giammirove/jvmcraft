//! Type-enforced stop-the-world safepoint framework.
//!
//! # Why this exists
//!
//! The copying collector moves objects. If a mutator thread reads or writes the
//! heap *while* the collector is relocating + freeing it, it dereferences moved
//! or freed memory — the "cross-thread wild-ref" crash class we kept chasing.
//! The old design guarded this with a hand-rolled atomic protocol (`requested`
//! flag + per-thread state + a spin/wait loop). Every bug was a missed corner of
//! that protocol: a thread that kept running after losing the GC claim, a
//! resume that raced a new collection, etc. The invariant "no mutator touches
//! the heap during evacuation" was *asserted at runtime*, never *enforced*.
//!
//! This module makes that invariant a **type-system fact**, modeled as a
//! reader/writer lock over "the world":
//!
//! * A mutator running Java bytecode holds a [`HeapAccess`] — a shared (read)
//!   guard. Many mutators hold one concurrently (they run in parallel).
//! * The GC coordinator holds a [`StoppedWorld`] — the exclusive (write) guard.
//!   Acquiring it *blocks until every `HeapAccess` is dropped*: that IS the
//!   stop-the-world guarantee, provided by the `RwLock`, not by a spin loop.
//!
//! Because a `RwLock` never grants a write guard while any read guard is live
//! (and vice-versa), it is **impossible** for evacuation (which requires
//! `&mut StoppedWorld`) to run while any mutator holds `HeapAccess`. The bug
//! class is unrepresentable: code that touched the heap without proving it holds
//! `HeapAccess`, or that evacuated without `StoppedWorld`, does not compile.
//!
//! # How a safepoint poll works
//!
//! A mutator polls [`WorldLock::poll_armed`] at back-branch / method-entry /
//! allocation points. If a collection is pending it **drops** its
//! read guard (letting the waiting writer proceed) and immediately tries to
//! **re-acquire** it — which blocks until the collector releases the write guard
//! at the end of the collection. Re-acquisition IS "resume"; it cannot succeed
//! while the GC holds the write guard, so a mutator can never resume into
//! bytecode mid-evacuation. The three historical resume/claim/arm races collapse
//! into the single, well-tested `RwLock` handoff.
//!
//! # What stays `unsafe`
//!
//! The guards prove *mutual exclusion*; they do not by themselves prove that a
//! given `obj_ref` deref is in-bounds. Root enumeration + the evacuator core
//! remain the audited `unsafe` region. The point of this module is to shrink the
//! "could race" surface to exactly the code that holds `&mut StoppedWorld`.


use std::sync::Arc;
use parking_lot::{Mutex, RawMutex, RawRwLock, RwLock};
use parking_lot::lock_api::{ArcMutexGuard, ArcRwLockReadGuard, ArcRwLockWriteGuard};

/// The world lock. One per VM, shared via `Arc` so guards can be `'static`
/// (owned) and stored in per-thread state without lifetime entanglement.
///
/// `()` payload: the lock protects *the right to touch the heap*, not a specific
/// datum. Mutators take it shared; the collector takes it exclusive.
/// Safepoint polling word bits (HotSpot SafepointMechanism's polling word).
/// Interpreter back-edges test the whole word with one load and take the slow
/// path only when it is nonzero.
/// A collector is stopping (or holds) the world: park at the next poll.
pub const POLL_GC_PENDING: u32 = 1;
/// Allocation reached the GC threshold: the next poll should collect.
pub const POLL_GC_NEEDED: u32 = 2;

/// SafepointMechanism: what tells the threads that a safepoint is wanted.
pub struct SafepointPoll {
    /// The bits above.
    word: std::sync::atomic::AtomicU32,
    /// Compiled code reads this page, and can't while the word isn't zero.
    #[cfg(all(jit, target_arch = "x86_64"))]
    page: super::polling_page::PollingPage,
}

impl SafepointPoll {
    fn new() -> Self {
        SafepointPoll {
            word: std::sync::atomic::AtomicU32::new(0),
            #[cfg(all(jit, target_arch = "x86_64"))]
            page: super::polling_page::PollingPage::new().expect("a page for polls"),
        }
    }
    /// For the interpreter, and in WebAssembly for compiled code too.
    pub(crate) fn word(&self) -> &std::sync::atomic::AtomicU32 { &self.word }
    #[cfg(all(jit, target_arch = "x86_64"))]
    pub(crate) fn page(&self) -> &super::polling_page::PollingPage { &self.page }

    #[inline]
    pub(crate) fn arm(&self, bits: u32) {
        let _before = self.word.fetch_or(bits, std::sync::atomic::Ordering::SeqCst);
        #[cfg(all(jit, target_arch = "x86_64"))]
        if _before == 0 { self.page.update(&self.word); }
    }
    #[inline]
    fn disarm(&self, bits: u32) {
        let _before = self.word.fetch_and(!bits, std::sync::atomic::Ordering::SeqCst);
        #[cfg(all(jit, target_arch = "x86_64"))]
        if _before != 0 && _before & !bits == 0 { self.page.update(&self.word); }
    }
}

/// Whoever has it may change the list of threads (Threads_lock).
pub struct ThreadsLock { _guard: ArcMutexGuard<RawMutex, ()> }

pub struct WorldLock {
    /// Also held while the world is stopped: a thread that is in native code can come or go at any
    /// time otherwise, and the collector has pointers into the list.
    threads: Arc<Mutex<()>>,
    lock: Arc<RwLock<()>>,
    /// Armed by `stop_the_world` and by
    /// allocation crossing the GC threshold (GenHeap::note_growth); the
    /// GC_NEEDED bit is disarmed by the poller that evaluates it
    /// (`disarm_gc_needed` before re-checking `Heap::gc_needed`).
    poll: SafepointPoll,
    /// Fast-path hint: set while a collector is trying to (or holds the) write
    /// guard. Mutators check this cheaply at every poll; only when set do they
    /// drop+reacquire. A relaxed load is enough — a missed `true` just delays a
    /// poll by one back-edge, and the writer's `write()` still blocks on the
    /// outstanding read guards regardless.
    gc_pending: std::sync::atomic::AtomicBool,
}

/// Proof that the caller is a mutator "running Java" and the world is NOT
/// stopped. Required (by `&`) for every heap read/write in the migrated paths.
/// Dropping it is the only way to let a collector acquire `StoppedWorld`.
pub struct HeapAccess {
    _guard: ArcRwLockReadGuard<RawRwLock, ()>,
}

/// Proof that the world is stopped: no mutator holds `HeapAccess`. Required
/// (by `&mut`) to evacuate/move objects. Only [`WorldLock::stop_the_world`]
/// can mint one, and it blocks until every `HeapAccess` is dropped.
pub struct StoppedWorld {
    _guard: ArcRwLockWriteGuard<RawRwLock, ()>,
    _threads: ThreadsLock,
    world: Arc<WorldLock>,
}

impl WorldLock {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            threads: Arc::default(),
            lock: Arc::new(RwLock::new(())),
            poll: SafepointPoll::new(),
            gc_pending: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Acquire mutator heap access (shared). Blocks only while a collection is
    /// actually in progress (a writer holds the guard). This is what a thread
    /// calls when it starts running Java, and what a parked mutator calls to
    /// resume after a collection.
    pub fn acquire(self: &Arc<Self>) -> HeapAccess {
        HeapAccess { _guard: self.lock.read_arc() }
    }

    /// Like `acquire`, also for a thread that others with access wait for: it goes before
    /// a collector that waits. For a short time only.
    #[cfg(jit)]
    pub(crate) fn acquire_nested(self: &Arc<Self>) -> HeapAccess {
        HeapAccess { _guard: self.lock.read_arc_recursive() }
    }

    /// True if a collector is requesting / holds the world. Cheap relaxed load;
    /// the mutator poll fast-path.
    /// Nothing that can wait for a safepoint may happen while the caller has it.
    pub fn lock_threads(&self) -> ThreadsLock { ThreadsLock { _guard: self.threads.lock_arc() } }

    #[inline]
    pub fn is_gc_pending(&self) -> bool {
        self.gc_pending.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn poll(&self) -> &SafepointPoll { &self.poll }

    /// Fast-path poll: is any safepoint request armed?
    #[inline(always)]
    pub fn poll_armed(&self) -> bool {
        self.poll.word.load(std::sync::atomic::Ordering::Acquire) != 0
    }

    /// Clear GC_NEEDED. The caller must re-evaluate `Heap::gc_needed` AFTER
    /// this (clear-then-check): an allocation arming concurrently either lands
    /// after the clear (bit stays set) or is visible to the re-check.
    #[inline]
    pub fn disarm_gc_needed(&self) {
        self.poll.disarm(POLL_GC_NEEDED);
    }

    /// Stop the world: acquire the exclusive guard. BLOCKS until every
    /// `HeapAccess` (read guard) has been dropped — the collector then has
    /// statically-exclusive access. Sets `gc_pending` first so mutators drop
    /// their access at the next poll instead of running until natural yield.
    ///
    /// Returns a `StoppedWorld` witness required by evacuation. When it is
    /// dropped, `gc_pending` clears and parked mutators re-acquire and resume.
    pub fn stop_the_world(self: &Arc<Self>) -> StoppedWorld {
        // Ask mutators to reach a poll and release their access.
        self.gc_pending.store(true, std::sync::atomic::Ordering::Release);
        // Arm the polling word after gc_pending is visible, so a poller that
        // sees the bit also sees the request.
        self.poll.arm(POLL_GC_PENDING);
        // Blocks until all outstanding read guards are dropped. parking_lot's
        // RwLock is write-preferring, so pending writers don't starve behind a
        // stream of new readers (a mutator that drops+reacquires at a poll will
        // queue behind us, not slip in).
        let guard = if std::env::var("JVMCRAFT_STW_STALL_FATAL").as_deref() == Ok("1") {
            // Diagnostic: if the write lock can't be taken in a few seconds, an
            // outstanding HeapAccess is stuck — abort loudly instead of hanging.
            self.lock.try_write_arc_for(std::time::Duration::from_secs(5))
                .expect("[WORLDLOCK_STALL] stop_the_world blocked >5s on write_arc — a \
                    thread holds HeapAccess without polling/dropping it (STW deadlock).")
        } else {
            self.lock.write_arc()
        };
        StoppedWorld { _guard: guard, _threads: self.lock_threads(), world: Arc::clone(self) }
    }
}

/// By `elapsed_millis` (SafepointTracing::end_of_last_safepoint_ms).
static END_OF_LAST_SAFEPOINT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(jit)]
pub(crate) fn end_of_last_safepoint_millis() -> u64 { END_OF_LAST_SAFEPOINT.load(std::sync::atomic::Ordering::Relaxed) }

impl Drop for StoppedWorld {
    fn drop(&mut self) {
        END_OF_LAST_SAFEPOINT.store(crate::runtime::time::elapsed_millis(), std::sync::atomic::Ordering::Relaxed);
        // Collection finished: clear the request so resuming mutators (which are
        // blocked in read_arc) proceed once the write guard is released (the
        // guard field drops right after this).
        self.world.poll.disarm(POLL_GC_PENDING);
        self.world.gc_pending.store(false, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, AtomicBool, Ordering};
    use std::sync::Barrier;

    /// What a thread does at a safepoint poll: gives its access up for a collector that waits,
    /// and gets it back after the collection. Whether there was one.
    fn poll(world: &Arc<WorldLock>, access: &mut Option<HeapAccess>) -> bool {
        if !world.is_gc_pending() { return false; }
        *access = None;
        *access = Some(world.acquire());
        true
    }

    /// The core guarantee: while a StoppedWorld is held, NO thread can hold a
    /// HeapAccess. We spin many mutators that poll, and a collector that stops
    /// the world and asserts it observes zero live accesses during evacuation.
    #[test]
    fn no_heap_access_during_stop_the_world() {
        let world = WorldLock::new();
        // Count of threads currently holding HeapAccess (incremented while held).
        let live = Arc::new(AtomicUsize::new(0));
        // Set by the collector while it holds StoppedWorld.
        let stopped = Arc::new(AtomicBool::new(false));
        let violations = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let n = 8;
        let barrier = Arc::new(Barrier::new(n + 1));

        let mut handles = vec![];
        for _ in 0..n {
            let (w, live, stopped, violations, stop, barrier) =
                (Arc::clone(&world), Arc::clone(&live), Arc::clone(&stopped),
                 Arc::clone(&violations), Arc::clone(&stop), Arc::clone(&barrier));
            handles.push(std::thread::spawn(move || {
                let mut acc = Some(w.acquire());
                live.fetch_add(1, Ordering::SeqCst);
                barrier.wait();
                while !stop.load(Ordering::Relaxed) {
                    // "Touch the heap": while we hold HeapAccess the world must
                    // NOT be stopped. If it is, that's a safety violation.
                    if stopped.load(Ordering::SeqCst) {
                        violations.fetch_add(1, Ordering::SeqCst);
                    }
                    // Poll: release+reacquire if a GC is pending. Around the
                    // release we are not "holding" for the count.
                    live.fetch_sub(1, Ordering::SeqCst);
                    poll(&w, &mut acc);
                    live.fetch_add(1, Ordering::SeqCst);
                }
                live.fetch_sub(1, Ordering::SeqCst);
            }));
        }

        barrier.wait();
        // Run several collections while mutators hammer their poll loop.
        for _ in 0..50 {
            let sw = world.stop_the_world();
            // Now we hold the write guard: by RwLock semantics, no read guard is
            // live. Assert the mutators' "touch" cannot see us stopped.
            stopped.store(true, Ordering::SeqCst);
            // The count of live HeapAccess holders MUST be zero here.
            assert_eq!(live.load(Ordering::SeqCst), 0,
                "a mutator held HeapAccess while the world was stopped");
            stopped.store(false, Ordering::SeqCst);
            drop(sw);
        }
        stop.store(true, Ordering::Relaxed);
        for h in handles { h.join().unwrap(); }
        assert_eq!(violations.load(Ordering::SeqCst), 0,
            "mutator observed stopped-world while holding HeapAccess");
    }

    /// A poll with no pending GC keeps access (does not park).
    #[test]
    fn poll_without_gc_does_not_park() {
        let world = WorldLock::new();
        let mut acc = Some(world.acquire());
        assert!(!poll(&world, &mut acc));
    }

    /// stop_the_world blocks until the sole mutator drops access at its poll,
    /// then the mutator resumes after the collection.
    #[test]
    fn stw_waits_for_poll_then_resumes() {
        let world = WorldLock::new();
        let mut acc = Some(world.acquire());
        let w2 = Arc::clone(&world);
        let done = Arc::new(AtomicBool::new(false));
        let d2 = Arc::clone(&done);
        let collector = std::thread::spawn(move || {
            let sw = w2.stop_the_world();     // blocks until acc drops at poll
            d2.store(true, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(20));
            drop(sw);
        });
        // Give the collector time to set gc_pending + block on write_arc.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!done.load(Ordering::SeqCst), "STW acquired while mutator held access");
        // Poll: releases access → collector proceeds → we block re-acquiring.
        assert!(poll(&world, &mut acc));
        // By the time poll returns, the collection has finished (we re-acquired
        // only after the write guard was released).
        assert!(done.load(Ordering::SeqCst));
        collector.join().unwrap();
    }
}
