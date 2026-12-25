use std::collections::{HashMap, VecDeque};
use super::safepoint::ThreadsLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

use crate::utils::ju4;

use super::jvm::SharedJVM;

/// Global safepoint state for stop-the-world GC. Lives in VmState so all
/// threads can read the `requested` flag and park when a collection is needed.
/// Matches HotSpot's SafepointSynchronize: one thread requests, all others park,
/// GC runs, all resume.
pub struct SafepointControl {
    /// Set to true by the GC-triggering thread to request all mutators to park.
    pub(crate) requested: AtomicBool,
    lock: Mutex<()>,
    /// Guard against recursive GC trigger (e.g. if mark phase allocates).
    pub(crate) gc_in_progress: AtomicBool,
}

impl SafepointControl {
    pub fn new() -> Self {
        Self {
            requested: AtomicBool::new(false),
            lock: Mutex::new(()),
            gc_in_progress: AtomicBool::new(false),
        }
    }

    /// Try to claim GC — returns true if this thread should run GC.
    ///
    /// On a successful claim we set `requested=true` IMMEDIATELY (before the
    /// coordinator's arm()/root-collection), so there is no window in which
    /// `gc_in_progress` is true but `requested` is still false. Otherwise a second
    /// thread that loses this CAS and then checks `requested` in safepoint_park
    /// could see false, decline to park, and run bytecode concurrently with the
    /// winner's evacuation (the cross-thread wild-ref crash). arm() later re-sets
    /// `requested` under `lock` for the resume-flip atomicity; setting it here too
    /// is idempotent and closes the claim→arm gap.
    pub fn try_start_gc(&self) -> bool {
        let won = self.gc_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok();
        if won {
            let _g = self.lock.lock().unwrap();
            self.requested.store(true, Ordering::Release);
        }
        won
    }
}

impl std::fmt::Debug for SafepointControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SafepointControl")
            .field("requested", &self.requested.load(Ordering::Relaxed))
            .finish()
    }
}

/// Thread-safe container for shared JVM state.
/// A single `RwLock<SharedJVM>` enforces mutual exclusion — only the thread
/// holding the write guard may access SharedJVM fields via `vm!()`.
/// Threads release the guard at safepoints (park, wait, sleep, monitor enter)
/// and re-acquire it when resuming execution.
///
/// `MonitorTable`, `ThreadRegistry`, and `CasLock` live outside the RwLock since
/// they are internally synchronized and must be accessible by parked threads.
pub struct VmState {
    /// Pinned shared JVM state. The Box never moves — raw pointers into it are stable.
    pub(crate) inner: Box<SharedJVM>,
    pub monitor_table: MonitorTable,
    pub thread_registry: ThreadRegistry,
    pub cas_lock: CasLock,
    /// The JavaVM of native code (`jni::java_vm`), once it was needed.
    pub(crate) java_vm: std::sync::OnceLock<usize>,
    pub safepoint: SafepointControl,
    /// Type-enforced stop-the-world lock (see runtime::safepoint). Mutators hold
    /// a shared `HeapAccess` while running Java; the collector takes the
    /// exclusive `StoppedWorld` to evacuate. Makes "mutator touches heap during
    /// evacuation" a compile-time impossibility. Coexists with `safepoint`
    /// (which still carries root submission) during migration.
    pub world: Arc<super::safepoint::WorldLock>,
}

impl std::fmt::Debug for VmState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VmState").finish()
    }
}

// SAFETY: SharedJVM is accessed by multiple threads via raw pointer.
// Java-level synchronization (ObjectMonitor) provides ordering where needed.
// Heap allocation uses internal atomic counter. Class loading is rare and protected by
// the class's own init flag. This matches HotSpot's threading model.
unsafe impl Send for VmState {}
unsafe impl Sync for VmState {}

impl VmState {
    pub fn new(world: Arc<super::safepoint::WorldLock>, shared: SharedJVM) -> Self {
        #[allow(unused_mut)]
        let mut inner = Box::new(shared);
        // The heap lives in the boxed SharedJVM (stable address) and the world
        // in an Arc, so the arena may keep raw pointers to both.
        inner.heap.attach_poll(world.poll());
        VmState {
            inner,
            monitor_table: MonitorTable::new(),
            thread_registry: ThreadRegistry::new(),
            cas_lock: CasLock::new(),
            java_vm: std::sync::OnceLock::new(),
            safepoint: SafepointControl::new(),
            world,
        }
    }

    /// Get a stable raw pointer to SharedJVM. Valid for the lifetime of VmState.
    pub fn shared_ptr(&self) -> *mut SharedJVM {
        &*self.inner as *const SharedJVM as *mut SharedJVM
    }
}


/// Reentrant mutex — same thread can lock multiple times without deadlocking.
/// Used for class loading (recursive: loading A loads parent B) and the hot
/// allocation path (`Heap::alloc_lock`).
///
/// Backed by `parking_lot::ReentrantMutex`: adaptive spin then futex-park (no
/// condvar-notify on every unlock, no per-lock `std::thread::current().id()`
/// syscall — parking_lot caches a cheap thread id in a thread-local). The
/// previous hand-rolled condvar version caused a lock convoy under the 4-thread
/// allocation benchmark (alloc_4t was ~20x slower than HotSpot and *worse* than
/// single-threaded). See benchmarks/bench.py --threads.
pub struct ReentrantMutex {
    inner: parking_lot::ReentrantMutex<()>,
    rank: Rank,
}

/// Mutex::Rank: a thread that has a lock may only take one that comes before it here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rank {
    /// Allocation
    Heap,
    /// Finding and defining classes, which can allocate their mirrors.
    Classes,
}

/// Mutex::check_rank, in tests and debug builds: how often this thread has the locks of each rank.
#[cfg(any(test, debug_assertions))]
mod held {
    use super::Rank;
    use std::cell::Cell;

    thread_local! { static HELD: [Cell<usize>; 2] = const { [Cell::new(0), Cell::new(0)] }; }

    pub(super) fn add(rank: Rank) {
        HELD.with(|held| {
            let has_it = held[rank as usize].get() > 0;
            assert!(has_it || held[..rank as usize].iter().all(|lower| lower.get() == 0), "{rank:?} is locked after a lock of a lower rank");
            held[rank as usize].set(held[rank as usize].get() + 1);
        });
    }
    pub(super) fn remove(rank: Rank) { HELD.with(|held| held[rank as usize].set(held[rank as usize].get() - 1)); }
}

impl std::fmt::Debug for ReentrantMutex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReentrantMutex").finish()
    }
}

impl ReentrantMutex {
    pub(crate) fn new(rank: Rank) -> Self { ReentrantMutex { inner: parking_lot::ReentrantMutex::new(()), rank } }

    pub fn lock(&self) -> ReentrantGuard<'_> {
        #[cfg(any(test, debug_assertions))]
        held::add(self.rank);
        ReentrantGuard { _guard: self.inner.lock(), _rank: self.rank }
    }
}

pub struct ReentrantGuard<'a> {
    _guard: parking_lot::ReentrantMutexGuard<'a, ()>,
    _rank: Rank,
}

#[cfg(any(test, debug_assertions))]
impl Drop for ReentrantGuard<'_> {
    fn drop(&mut self) { held::remove(self._rank); }
}

/// Per-thread Parker (matches HotSpot Parker in os_posix.cpp).
/// Parker::park decrements count if > 0, else does a condvar wait.
/// Unpark sets count to 1 and signals condvar.
pub struct Parker {
    inner: Mutex<ParkerState>,
    cond: Condvar,
}

impl std::fmt::Debug for Parker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parker").finish()
    }
}

struct ParkerState {
    counter: i32,
}

impl Parker {
    pub fn new() -> Self {
        Parker {
            inner: Mutex::new(ParkerState { counter: 0 }),
            cond: Condvar::new(),
        }
    }

    /// Park the current thread. If counter > 0, consume the permit and return immediately.
    /// Otherwise block until unpark() is called or the timeout expires.
    pub fn park(&self, is_absolute: bool, time_nanos: i64) {
        let mut state = self.inner.lock().unwrap();

        // Fast path: permit available
        if state.counter > 0 {
            state.counter = 0;
            return;
        }

        if time_nanos < 0 || (is_absolute && time_nanos == 0) {
            return;
        }

        if time_nanos == 0 {
            // Indefinite wait
            while state.counter == 0 {
                state = self.cond.wait(state).unwrap();
            }
        } else {
            let duration = if is_absolute {
                // Absolute time in ms since epoch
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as i64;
                let wait_ms = time_nanos - now_ms;
                if wait_ms <= 0 {
                    return;
                }
                Duration::from_millis(wait_ms as u64)
            } else {
                // Relative time in nanoseconds
                Duration::from_nanos(time_nanos as u64)
            };

            let result = self.cond.wait_timeout(state, duration).unwrap();
            state = result.0;
        }

        state.counter = 0;
    }

    /// PlatformEvent::park: until there is a permit, or for some time.
    pub(crate) fn wait_for_permit(&self, timeout: Option<Duration>) {
        let state = self.inner.lock().unwrap();
        let no_permit = |state: &mut ParkerState| state.counter == 0;
        let mut state = match timeout {
            Some(timeout) => self.cond.wait_timeout_while(state, timeout, no_permit).unwrap().0,
            None => self.cond.wait_while(state, no_permit).unwrap(),
        };
        state.counter = 0;
    }

    /// Unpark: set counter to 1 and signal the condvar.
    pub fn unpark(&self) {
        let mut state = self.inner.lock().unwrap();
        state.counter = 1;
        self.cond.notify_one();
        drop(state);
    }

    /// Clear any pending permit WITHOUT parking (HotSpot ParkEvent::reset).
    /// JavaThread::sleep_nanos resets its _SleepEvent before parking so a stale
    /// unpark from a PREVIOUS interrupt (e.g. a self-interrupt whose permit was
    /// never consumed because sleep threw at entry) can't wake a later sleep
    /// instantly.
    pub fn reset(&self) {
        self.inner.lock().unwrap().counter = 0;
    }
}

/// Per-object monitor (matches HotSpot ObjectMonitor).
/// Owner thread + recursion count + wait/notify condvar.
#[derive(Debug)]
pub struct ObjectMonitor {
    inner: Mutex<MonitorState>,
    entry_cond: Condvar,
}

/// ObjectWaiter: a thread in Object.wait that wasn't notified yet.
#[derive(Debug)]
struct Waiter {
    vm_id: u64,
    sync: Arc<ThreadSync>,
}

/// How a thread comes out of the wait set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wakeup {
    /// By notify or notifyAll: it owns the monitor again.
    Notified,
    /// After its time, or by an interrupt: it has to enter the monitor.
    Other,
}

/// ObjectMonitor::_owner. `Anonymous` is HotSpot's ANONYMOUS_OWNER: the
/// monitor was inflated by a thread other than the one holding the object's
/// fast lock, which doesn't know the owner (it only sees the lock bits). The
/// owner claims it from its LockStack on its next enter/exit/wait/notify
/// (ObjectSynchronizer::inflate_impl, CASE: inflated).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Free,
    Anonymous,
    Thread(ThreadId),
}

#[derive(Debug)]
struct MonitorState {
    owner: Owner,
    /// Holds by the owner (1 = entered once). HotSpot's _recursions is this - 1.
    recursions: u64,
    /// _wait_set, the first to be notified first.
    wait_set: VecDeque<Waiter>,
}

impl ObjectMonitor {
    pub fn new() -> Self {
        ObjectMonitor {
            inner: Mutex::new(MonitorState {
                owner: Owner::Free,
                recursions: 0,
                wait_set: VecDeque::new(),
            }),
            entry_cond: Condvar::new(),
        }
    }

    /// monitorenter: acquire the lock. Reentrant for same thread.
    pub fn enter(&self) {
        let tid = std::thread::current().id();
        let mut state = self.inner.lock().unwrap();

        loop {
            match state.owner {
                Owner::Free => {
                    state.owner = Owner::Thread(tid);
                    state.recursions = 1;
                    return;
                }
                Owner::Thread(owner) if owner == tid => {
                    state.recursions += 1;
                    return;
                }
                _ => {
                    state = self.entry_cond.wait(state).unwrap();
                }
            }
        }
    }

    /// Try to enter without blocking. Returns true if acquired.
    pub fn try_enter(&self) -> bool {
        let tid = std::thread::current().id();
        let mut state = self.inner.lock().unwrap();
        match state.owner {
            Owner::Free => {
                state.owner = Owner::Thread(tid);
                state.recursions = 1;
                true
            }
            Owner::Thread(owner) if owner == tid => {
                state.recursions += 1;
                true
            }
            _ => false,
        }
    }

    /// monitorexit: release one recursion level. When recursions hits 0, release ownership.
    ///
    /// Returns `false` if this thread is NOT the owner — the caller should throw
    /// IllegalMonitorStateException (JVMS §6.5.monitorexit). HotSpot makes a
    /// monitorexit by a non-owner an error, never a silent state mutation. We must
    /// NOT decrement here in that case: blindly doing `recursions -= 1` on an
    /// unowned monitor underflows the count (0 -> u64::MAX) and, worse, corrupts a
    /// DIFFERENT thread's lock if obj_ref names a monitor someone else owns —
    /// turning a mislabeled monitorexit into a lost unlock + permanent deadlock.
    #[must_use]
    pub fn exit(&self) -> bool {
        let tid = std::thread::current().id();
        let mut state = self.inner.lock().unwrap();

        if state.owner != Owner::Thread(tid) {
            // Not the owner — refuse (caller throws IllegalMonitorStateException).
            return false;
        }

        state.recursions -= 1;
        if state.recursions == 0 {
            state.owner = Owner::Free;
            self.entry_cond.notify_one();
        }
        true
    }

    /// The first part of ObjectMonitor::wait: into the wait set, and out of the monitor. Returns how often
    /// the thread had entered it.
    pub(crate) fn start_waiting(&self, vm_id: u64, sync: Arc<ThreadSync>) -> u64 {
        let mut state = self.inner.lock().unwrap();
        debug_assert!(state.owner == Owner::Thread(std::thread::current().id()), "wait by non-owner");
        state.wait_set.push_back(Waiter { vm_id, sync });
        state.owner = Owner::Free;
        self.entry_cond.notify_one();
        std::mem::take(&mut state.recursions)
    }

    /// The thread goes on. notify has taken it out of the wait set, or else it does that itself.
    pub(crate) fn stop_waiting(&self, vm_id: u64, recursions: u64) -> Wakeup {
        let mut state = self.inner.lock().unwrap();
        if let Some(place) = state.wait_set.iter().position(|waiter| waiter.vm_id == vm_id) {
            state.wait_set.remove(place);
            return Wakeup::Other;
        }
        // reenter_internal
        let mut state = self.entry_cond.wait_while(state, |state| state.owner != Owner::Free).unwrap();
        state.owner = Owner::Thread(std::thread::current().id());
        state.recursions = recursions;
        Wakeup::Notified
    }

    /// Of the owner, after it has entered again.
    pub(crate) fn set_recursions(&self, recursions: u64) { self.inner.lock().unwrap().recursions = recursions; }

    /// notify_internal, for the first waiter or all. `on_notify` gets the number of each thread, which
    /// can't go on before this returns.
    pub(crate) fn notify(&self, all: bool, mut on_notify: impl FnMut(u64)) {
        let mut state = self.inner.lock().unwrap();
        let count = if all { state.wait_set.len() } else { state.wait_set.len().min(1) };
        for waiter in state.wait_set.drain(..count) {
            on_notify(waiter.vm_id);
            waiter.sync.wait_event.unpark();
        }
    }

    /// True if the CURRENT thread owns this monitor (HotSpot
    /// ObjectMonitor CHECK_OWNER — wait/notify/notifyAll on a monitor the
    /// caller doesn't own must throw IllegalMonitorStateException, JLS §17.2.4).
    pub fn owned_by_current(&self) -> bool {
        self.inner.lock().unwrap().owner == Owner::Thread(std::thread::current().id())
    }

    /// ObjectMonitor::is_owner_anonymous.
    pub fn is_owner_anonymous(&self) -> bool {
        self.inner.lock().unwrap().owner == Owner::Anonymous
    }

    /// Inflation (ObjectSynchronizer::inflate_impl): publish this monitor as
    /// the object's by swinging its lock bits (`install_mark`, a CAS on the
    /// header word), then set the owner: the current thread with `holds`
    /// holds (it had the object fast-locked), `Anonymous` (another thread
    /// has it fast-locked), or none (it was unlocked). Both happen under the
    /// monitor's lock, so no thread that sees the inflated header can observe
    /// the monitor before its owner is set. Returns false (monitor untouched)
    /// if the CAS lost a race — the caller re-reads the header and retries.
    pub(crate) fn install(&self, install_mark: impl FnOnce() -> bool, fast_locked: bool, own: bool, holds: u64) -> bool {
        let mut state = self.inner.lock().unwrap();
        if !install_mark() {
            return false;
        }
        debug_assert!(state.owner == Owner::Free, "inflating over an owned monitor");
        if fast_locked {
            if own {
                state.owner = Owner::Thread(std::thread::current().id());
                state.recursions = holds;
            } else {
                state.owner = Owner::Anonymous;
            }
        }
        true
    }

    /// ObjectMonitor::set_owner_from_anonymous + set_recursions: the thread
    /// whose LockStack holds the object `holds` times claims ownership.
    pub(crate) fn claim_anonymous(&self, holds: u64) -> bool {
        let mut state = self.inner.lock().unwrap();
        if state.owner != Owner::Anonymous {
            return false;
        }
        state.owner = Owner::Thread(std::thread::current().id());
        state.recursions = holds;
        true
    }
}

/// HotSpot's per-thread LockStack (lockStack.hpp): the objects the thread
/// holds fast-locked (lock bits FAST_LOCKED), most recent on top. Recursive
/// fast locking pushes the same object again, only on top. Capacity matches
/// HotSpot's LockStackSize default; a full stack makes the next enter
/// inflate the bottom entry. The entries are GC roots (LockStack::oops_do).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct LockStack {
    pub(crate) elems: [ju4; LockStack::CAPACITY],
    pub(crate) top: usize,
}

impl LockStack {
    pub const CAPACITY: usize = 8;

    pub const fn new() -> Self {
        LockStack { elems: [0; Self::CAPACITY], top: 0 }
    }

    #[inline(always)]
    pub fn is_full(&self) -> bool { self.top == Self::CAPACITY }

    #[inline(always)]
    pub fn is_empty(&self) -> bool { self.top == 0 }

    #[inline(always)]
    pub fn push(&mut self, obj: ju4) {
        debug_assert!(!self.is_full());
        self.elems[self.top] = obj;
        self.top += 1;
    }

    #[inline(always)]
    pub fn bottom(&self) -> ju4 {
        debug_assert!(!self.is_empty());
        self.elems[0]
    }

    /// True if `obj` is the most recently locked object.
    #[inline(always)]
    pub fn top_is(&self, obj: ju4) -> bool {
        self.top != 0 && self.elems[self.top - 1] == obj
    }

    /// True if the two topmost entries are `obj` (a recursive top lock).
    #[inline(always)]
    pub fn top_two_are(&self, obj: ju4) -> bool {
        self.top >= 2 && self.elems[self.top - 1] == obj && self.elems[self.top - 2] == obj
    }

    #[inline(always)]
    pub fn pop(&mut self) {
        debug_assert!(!self.is_empty());
        self.top -= 1;
        self.elems[self.top] = 0;
    }

    /// LockStack::try_recursive_enter.
    #[inline(always)]
    pub fn try_recursive_enter(&mut self, obj: ju4) -> bool {
        if self.is_full() || !self.top_is(obj) {
            return false;
        }
        self.push(obj);
        true
    }

    /// LockStack::try_recursive_exit.
    #[inline(always)]
    pub fn try_recursive_exit(&mut self, obj: ju4) -> bool {
        if !self.top_two_are(obj) {
            return false;
        }
        self.pop();
        true
    }

    pub fn contains(&self, obj: ju4) -> bool {
        self.elems[..self.top].contains(&obj)
    }

    /// LockStack::is_recursive: held more than once.
    pub fn is_recursive(&self, obj: ju4) -> bool {
        self.count(obj) > 1
    }

    pub fn count(&self, obj: ju4) -> u64 {
        self.elems[..self.top].iter().filter(|&&e| e == obj).count() as u64
    }

    /// LockStack::remove: drop every entry of `obj`, keeping the order of the
    /// rest. Returns how many there were.
    pub fn remove(&mut self, obj: ju4) -> u64 {
        let mut w = 0;
        for r in 0..self.top {
            let e = self.elems[r];
            if e != obj {
                self.elems[w] = e;
                w += 1;
            }
        }
        let removed = (self.top - w) as u64;
        for e in &mut self.elems[w..self.top] {
            *e = 0;
        }
        self.top = w;
        removed
    }

    /// The live entries, for the GC (LockStack::oops_do).
    pub fn oops_mut(&mut self) -> &mut [ju4] {
        &mut self.elems[..self.top]
    }
}

/// Monitor table: maps object refs to their inflated monitors (on demand).
/// Like HotSpot, monitors are lazily created on first synchronization.
///
/// Backed by a sharded `DashMap` (not a single `Mutex<HashMap>`): every
/// monitorenter/exit calls `get_monitor`, so a global mutex serialized all
/// synchronization across threads even when they locked DIFFERENT objects
/// (the sync_uncont benchmark was ~4x HotSpot). DashMap shards by key hash, so
/// threads touching distinct objects hit distinct shard locks.
#[derive(Debug)]
pub struct MonitorTable {
    monitors: dashmap::DashMap<ju4, Arc<ObjectMonitor>>,
}

impl MonitorTable {
    pub fn new() -> Self {
        MonitorTable {
            monitors: dashmap::DashMap::new(),
        }
    }

    /// The objects whose monitor knows its owner, and that
    pub(crate) fn owners(&self) -> Vec<(ju4, ThreadId)> {
        self.monitors.iter().filter_map(|entry| match entry.value().inner.lock().unwrap().owner {
            Owner::Thread(owner) => Some((*entry.key(), owner)),
            _ => None,
        }).collect()
    }

    /// ObjectSynchronizer::release_monitors_owned_by_thread
    pub(crate) fn release_owned_by_current(&self) {
        for monitor in self.monitors.iter() { while monitor.exit() {} }
    }

    /// Get or create the monitor for an object ref.
    pub fn get_monitor(&self, obj_ref: ju4) -> Arc<ObjectMonitor> {
        // Fast path: read-only shard lock if already present (the common case —
        // a monitor is created once then re-entered many times).
        if let Some(m) = self.monitors.get(&obj_ref) {
            return m.clone();
        }
        self.monitors
            .entry(obj_ref)
            .or_insert_with(|| Arc::new(ObjectMonitor::new()))
            .clone()
    }

    /// Snapshot all current monitor keys (raw oop addresses). Used by the GC
    /// coordinator to ask the collector which of them moved.
    pub fn snapshot_keys(&self) -> Vec<ju4> {
        self.monitors.iter().map(|e| *e.key()).collect()
    }

    /// Rekey the monitor table after a MOVING (copying) collection. The table is
    /// keyed by an object's raw oop ADDRESS, which the collector just changed for
    /// every evacuated object. Without rekeying, a thread that entered a monitor
    /// at the old address and then has its object moved would, on the next
    /// monitorenter/exit, look up the NEW address — find no entry — and get a
    /// fresh unowned ObjectMonitor, losing the lock it actually holds (→ the
    /// gc_while_waiting deadlock: a worker's `lock` moves while it is blocked in
    /// Object.wait(), and its re-acquire/monitorexit then operate on a different
    /// monitor than the one it owns).
    ///
    /// `moved` has the new address of each object that was evacuated, or None for one
    /// that is gone, and its monitor with it (ObjectMonitor::deflate_monitor). 1:1 with
    /// HotSpot, where the ObjectMonitor travels with the object (its pointer lives
    /// in the object's mark word) — moving the oop moves the monitor association.
    /// Must run STW, after evacuation, while the from-space forwarding records are
    /// still readable (before the old space is dropped).
    pub fn rekey_after_gc(&self, moved: &[(ju4, Option<ju4>)]) {
        // All old keys go first: a new one can be the old one of another object.
        let entries: Vec<(Option<ju4>, Arc<ObjectMonitor>)> = moved.iter()
            .filter_map(|&(old, new)| self.monitors.remove(&old).map(|(_, monitor)| (new, monitor))).collect();
        for (new, monitor) in entries {
            if let Some(new) = new { self.monitors.insert(new, monitor); }
        }
    }
}

/// JavaThread execution state, mirroring HotSpot's `JavaThreadState`
/// (globalDefinitions.hpp). The GC safepoint protocol reads this to decide who
/// must roll to a poll vs. who is already in a safepoint-safe region.
///
/// `IN_NATIVE`/`BLOCKED` are "safepoint-safe": the thread is in a Rust/native
/// routine (or parked) that will NOT mutate its Java frames until it transitions
/// back to `IN_JAVA`, and that return transition runs `block_if_requested` —
/// so the coordinator can walk such a thread's frames as roots with no race.
/// `IN_JAVA` threads run bytecode and must reach a safepoint poll (back-branch /
/// method-entry / allocation) and park before the collection proceeds.
pub mod thread_state {
    pub const IN_JAVA: u8 = 0;
    pub const IN_NATIVE: u8 = 1;
    pub const BLOCKED: u8 = 2;
    /// Rolled to a safepoint poll and submitted own frame roots; waiting for the
    /// collection to finish. The coordinator does NOT scan its frames (already
    /// submitted) and counts it as accounted-for.
    pub const PARKED: u8 = 3;
}

/// Thread-level synchronization state. Each JavaThread gets one.
pub struct ThreadSync {
    pub parker: Parker,
    /// Separate park event for Thread.sleep — HotSpot's `_SleepEvent`. Kept
    /// distinct from `parker` (the JSR166 LockSupport parker) so a
    /// LockSupport.unpark permit can't cut a sleep short and vice versa.
    /// JavaThread::interrupt() unparks BOTH.
    pub sleep_event: Parker,
    /// _ParkEvent, for Object.wait.
    pub(crate) wait_event: Parker,
    pub shutdown: std::sync::atomic::AtomicBool,
    /// HotSpot JavaThreadState. See `thread_state`. Only meaningful under
    /// gc/tlab; defaults to IN_JAVA.
    pub state: std::sync::atomic::AtomicU8,
}

impl std::fmt::Debug for ThreadSync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadSync").finish()
    }
}

impl ThreadSync {
    pub fn new() -> Self {
        ThreadSync {
            parker: Parker::new(),
            sleep_event: Parker::new(),
            wait_event: Parker::new(),
            shutdown: std::sync::atomic::AtomicBool::new(false),
            state: std::sync::atomic::AtomicU8::new(thread_state::IN_JAVA),
        }
    }

    pub fn request_shutdown(&self) {
        self.shutdown.store(true, std::sync::atomic::Ordering::Release);
        self.parker.unpark();
        self.wait_event.unpark();
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Set the thread's execution state (Release so a coordinator that observes
    /// IN_NATIVE/BLOCKED also sees the frames published before the transition).
    #[inline]
    pub fn set_state(&self, s: u8) {
        self.state.store(s, std::sync::atomic::Ordering::Release);
    }

    #[inline]
    pub fn get_state(&self) -> u8 {
        self.state.load(std::sync::atomic::Ordering::Acquire)
    }

}

/// Global CAS lock — like HotSpot Zero interpreter which uses a mutex for all
/// CAS operations since it can't use hardware atomics on interpreter-managed memory.
#[derive(Debug)]
pub struct CasLock {
    lock: Mutex<()>,
}

impl CasLock {
    pub fn new() -> Self {
        CasLock { lock: Mutex::new(()) }
    }

    /// Hold this guard for the duration of a CAS operation to ensure atomicity.
    ///
    /// Poison-TOLERANT: if another thread panicked while holding this lock, we
    /// recover the guard rather than re-panicking. The `()` payload has no
    /// invariant to corrupt, so proceeding is safe — and crucially it stops a
    /// single thread's failure (e.g. a bad Unsafe access) from cascading into a
    /// VM-wide double-panic → SEGV across every other thread doing a CAS. The
    /// original panic still surfaces on its own thread with its real message.
    pub fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Monotonic source of stable VM-internal thread ids. Never reused, never
/// derived from a movable oop — the registry key must be move-stable (1:1 with
/// HotSpot's native Thread* identity). Starts at 1 so 0 means "unassigned".
pub static NEXT_VM_THREAD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Allocate the next stable VM-internal thread id.
pub fn next_vm_thread_id() -> u64 {
    NEXT_VM_THREAD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Registry mapping STABLE vm_id → ThreadEntry (for unpark lookup + GC frame
/// walking). Keyed by vm_id (move-stable), NOT the Thread-mirror oop — the oop
/// is a rooted VALUE in the entry. Lives in SharedJVM so all threads can find
/// each other's Parkers. Also holds JoinHandles so JVM::drop can join threads.
pub struct ThreadRegistry {
    threads: Mutex<HashMap<u64, ThreadEntry>>,
    /// Deferred unpark permits for a Thread-mirror ref that `unpark` could NOT
    /// resolve to a live registered thread (e.g. an unpark that arrives before the
    /// target registers, or for a ref not currently in the table). HotSpot's
    /// unpark NEVER drops a permit — it records it on the target's Parker so the
    /// next park returns immediately. We mirror that: an unresolved unpark parks a
    /// pending permit here, and `register` (and get_sync) flush it onto the
    /// target's Parker when the thread appears, so a cross-thread unpark can never
    /// be lost (the worldgen completion lost-wakeup class). Keyed by the mirror ref
    /// (a value, not a durable oop-address table — it's drained on register and
    /// otherwise a small transient set), consistent with the vm_id-keyed design.
    pending_unparks: Mutex<std::collections::HashSet<ju4>>,
    handles: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Daemon-thread join handles. Kept SEPARATE from `handles` so `join_all`
    /// (the DestroyJavaVM "wait for non-daemon threads" path) does NOT wait on
    /// daemons — HotSpot semantics: daemons don't keep the VM alive. But JVM::drop
    /// DOES join these (bounded) so a dropped VM's daemons quiesce before the next
    /// VM in the same process starts, instead of racing it (the multi-VM teardown
    /// SIGSEGV). Previously daemon handles were dropped at spawn → un-joinable.
    daemon_handles: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// How many threads that aren't daemons native code has attached.
    attached: Mutex<usize>,
    counts: Mutex<ThreadCounts>,
    detached: Condvar,
}

/// One registered thread: its sync state and a STABLE raw pointer to its
/// `JavaThread` (set by the thread itself once its address is final — see
/// `set_self_ptr`). The pointer lets a GC coordinator walk a safepoint-safe
/// (IN_NATIVE/BLOCKED) thread's frames as roots. `jt_ptr` is 0 until published.
#[derive(Clone)]
pub struct ThreadEntry {
    pub sync: Arc<ThreadSync>,
    /// `*mut JavaThread` as usize (raw pointers aren't Send). 0 = not yet set.
    pub jt_ptr: usize,
    /// The thread's Thread-mirror oop. A rooted GC VALUE (the collector rewrites
    /// it in place on a move) — NOT a key. The unpark path looks a thread up by
    /// this oop; it stays valid across GCs because the entry is keyed by the
    /// move-stable vm_id, and this field is updated by collect_gc_roots.
    pub thread_obj: ju4,
    is_daemon: bool,
    /// ThreadService::current_thread_exiting was called.
    is_exiting: bool,
}

/// Of ThreadService. The compilers' threads aren't Java threads here.
#[derive(Clone, Copy, Default)]
pub(crate) struct ThreadCounts { pub(crate) started: usize, pub(crate) live: usize, pub(crate) peak: usize, pub(crate) daemons: usize }

impl std::fmt::Debug for ThreadRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadRegistry").finish()
    }
}

impl ThreadRegistry {
    pub fn new() -> Self {
        ThreadRegistry {
            threads: Mutex::new(HashMap::new()),
            pending_unparks: Mutex::new(std::collections::HashSet::new()),
            handles: Mutex::new(Vec::new()),
            daemon_handles: Mutex::new(Vec::new()),
            attached: Mutex::new(0),
            counts: Default::default(),
            detached: Condvar::new(),
        }
    }

    /// Deliver an unpark to the thread whose Thread-mirror is `thread_ref`, 1:1
    /// with HotSpot's Unsafe::unpark: the permit is NEVER lost. If the target is
    /// registered, arm its Parker directly. If not (unpark-before-register, or a
    /// ref not currently in the table), record a DEFERRED permit so the next
    /// `register` for that ref arms the Parker — the thread's subsequent `park`
    /// then returns immediately instead of blocking forever (the cross-thread
    /// lost-wakeup that stalls worldgen completion). `thread_ref == 0` is a no-op.
    pub fn unpark_by_ref(&self, thread_ref: ju4) {
        if thread_ref == 0 { return; }
        // Hold `threads` across the check+defer so a concurrent register can't
        // slip between "not found" and "record pending" and lose the permit.
        let threads = self.threads.lock().unwrap();
        if let Some(e) = threads.values().find(|e| e.thread_obj == thread_ref) {
            e.sync.parker.unpark();
        } else {
            self.pending_unparks.lock().unwrap().insert(thread_ref);
        }
    }

    /// HotSpot JavaThread::interrupt() VM-wakeup half, dispatched by
    /// Thread.interrupt0. Wakes the target out of BOTH park flavors:
    ///   _SleepEvent->unpark()  — a Thread.sleep in progress
    ///   parker()->unpark()     — a LockSupport.park / awaitNanos in progress
    /// The Java-level `interrupted` field is already set by the caller's
    /// bytecode; the woken thread re-reads it and throws/returns per its API.
    pub fn interrupt_by_ref(&self, thread_ref: ju4) {
        if thread_ref == 0 { return; }
        let threads = self.threads.lock().unwrap();
        if let Some(e) = threads.values().find(|e| e.thread_obj == thread_ref) {
            e.sync.sleep_event.unpark();
            e.sync.wait_event.unpark();
            e.sync.parker.unpark();
        }
        // No deferred permit for interrupt: unlike LockSupport.unpark (a permit
        // with visible semantics), an interrupt of a not-yet-registered thread is
        // fully represented by the already-set `interrupted` field — the thread
        // checks it before its first blocking op (HotSpot is_interrupted(true)).
    }

    /// Register a daemon thread's join handle (see `daemon_handles`).
    pub fn add_daemon_handle(&self, handle: std::thread::JoinHandle<()>) {
        self.daemon_handles.lock().unwrap().push(handle);
    }

    /// Register a thread under its STABLE vm_id. `thread_obj` is the current
    /// Thread-mirror oop (stored as a rooted value, updated on GC moves).
    pub fn register(&self, _lock: &ThreadsLock, vm_id: u64, thread_obj: ju4, sync: Arc<ThreadSync>, is_daemon: bool) {
        // Claim any DEFERRED unpark permit for this mirror ref before publishing —
        // an unpark that arrived before we registered must not be lost (HotSpot
        // records the permit regardless of registration order). If one is pending,
        // pre-arm the Parker so the thread's first park returns immediately.
        if thread_obj != 0 && self.pending_unparks.lock().unwrap().remove(&thread_obj) {
            sync.parker.unpark();
        }
        self.threads.lock().unwrap().insert(vm_id, ThreadEntry { sync, jt_ptr: 0, thread_obj, is_daemon, is_exiting: false });
        // ThreadService::add_thread
        let mut counts = self.counts.lock().unwrap();
        counts.started += 1;
        counts.live += 1;
        counts.daemons += is_daemon as usize;
        counts.peak = counts.peak.max(counts.live);
    }

    /// ThreadService::current_thread_exiting
    pub(crate) fn thread_exiting(&self, vm_id: u64) {
        if let Some(entry) = self.threads.lock().unwrap().get_mut(&vm_id) {
            if !std::mem::replace(&mut entry.is_exiting, true) { self.count_exit(entry.is_daemon); }
        }
    }

    /// ThreadService::decrement_thread_counts
    fn count_exit(&self, is_daemon: bool) {
        let mut counts = self.counts.lock().unwrap();
        counts.live -= 1;
        counts.daemons -= is_daemon as usize;
    }

    pub(crate) fn counts(&self) -> ThreadCounts { *self.counts.lock().unwrap() }

    /// ThreadService::reset_peak_thread_count
    pub(crate) fn reset_peak(&self) {
        let mut counts = self.counts.lock().unwrap();
        counts.peak = counts.live;
    }

    /// Calls `f` with the threads and their java.lang.Thread, oldest first. None of them ends meanwhile, but they
    /// run: only what may be read at the same time is safe.
    pub(crate) fn with_threads<T>(&self, f: impl FnOnce(&[(ju4, *mut super::jvm::JavaThread)]) -> T) -> T {
        let threads = self.threads.lock().unwrap();
        let mut list: Vec<_> = threads.iter().filter(|(_, e)| e.thread_obj != 0 && e.jt_ptr != 0 && !e.is_exiting).collect();
        list.sort_unstable_by_key(|(id, _)| **id);
        let list: Vec<_> = list.into_iter().map(|(_, e)| (e.thread_obj, e.jt_ptr as *mut super::jvm::JavaThread)).collect();
        f(&list)
    }

    // NOTE: rehash_after_gc DELETED. The registry is keyed by the move-stable
    // vm_id now, so a moving/copying GC never invalidates a key — there is
    // nothing to rehash. The Thread-mirror oop is a rooted VALUE
    // (ThreadEntry.thread_obj), updated in place by collect_gc_roots. This is the
    // "no durable table keyed by a movable oop" rule applied to the last offender.

    /// Remove a thread from the registry (called as the thread exits, once it
    /// will no longer execute Java or be scanned). Critical: its `JavaThread`
    /// is about to be dropped, so the stale `jt_ptr` must not remain scannable.
    pub fn unregister(&self, _lock: &ThreadsLock, vm_id: u64) {
        let entry = self.threads.lock().unwrap().remove(&vm_id);
        if let Some(entry) = entry.filter(|entry| !entry.is_exiting) { self.count_exit(entry.is_daemon); }
    }

    /// Publish this thread's stable `JavaThread` address so the GC coordinator
    /// can walk its frames when it is safepoint-safe. Called by the thread on
    /// itself once its `JavaThread` lives at its final address (main: after
    /// bootstrap; spawned: at the top of its run closure).
    pub fn set_self_ptr(&self, vm_id: u64, jt_ptr: usize) {
        if let Some(e) = self.threads.lock().unwrap().get_mut(&vm_id) {
            e.jt_ptr = jt_ptr;
        }
    }


    pub(crate) fn add_attached(&self) { *self.attached.lock().unwrap() += 1; }

    pub(crate) fn remove_attached(&self) {
        *self.attached.lock().unwrap() -= 1;
        self.detached.notify_all();
    }

    /// The java.lang.Thread of a thread that was registered without one.
    pub(crate) fn thread_obj(&self, vm_id: u64) -> Option<ju4> { self.threads.lock().unwrap().get(&vm_id).map(|entry| entry.thread_obj) }

    pub(crate) fn set_thread_obj(&self, vm_id: u64, thread_obj: ju4) {
        if let Some(e) = self.threads.lock().unwrap().get_mut(&vm_id) { e.thread_obj = thread_obj; }
    }

    pub fn add_handle(&self, handle: std::thread::JoinHandle<()>) {
        self.handles.lock().unwrap().push(handle);
    }

    /// Number of registered threads (GC safepoint: how many must park; TLAB:
    /// divisor for per-thread slab sizing).
    pub fn thread_count(&self) -> usize {
        self.threads.lock().unwrap().len()
    }


    /// OTHER threads (excluding `self_tid`) still running Java that the
    /// coordinator must wait on before collecting. A thread is accounted-for —
    /// and thus NOT returned here — when it is:
    ///   - PARKED at a safepoint poll (submitted its own roots), or
    ///   - safepoint-safe IN_NATIVE/BLOCKED (coordinator walks its frames), or
    ///   - shut down.
    ///
    /// Only state == IN_JAVA threads remain; they WILL hit a poll in bounded
    /// time, so waiting on exactly these never deadlocks. (The earlier bug:
    /// PARKED threads were treated as still-running and waited on forever.)
    pub fn running_java_tids_excluding(&self, self_vm_id: u64) -> Vec<u64> {
        let threads = self.threads.lock().unwrap();
        threads.iter()
            .filter(|(k, e)| {
                **k != self_vm_id
                    && e.sync.get_state() == thread_state::IN_JAVA
                    && !e.sync.is_shutdown()
            })
            .map(|(k, _)| *k)
            .collect()
    }

    /// Diagnostic dump: tid/state/shutdown/jt_ptr for every registered thread,
    /// excluding the coordinator. Used by the do_gc_stw stall detector to name
    /// the thread(s) the coordinator is still waiting on.
    pub fn debug_thread_states(&self, self_vm_id: u64) -> String {
        let threads = self.threads.lock().unwrap();
        let mut out = String::new();
        for (k, e) in threads.iter() {
            let st = match e.sync.get_state() {
                thread_state::IN_JAVA => "IN_JAVA",
                thread_state::IN_NATIVE => "IN_NATIVE",
                thread_state::BLOCKED => "BLOCKED",
                thread_state::PARKED => "PARKED",
                _ => "??",
            };
            // For an IN_JAVA thread the coordinator is stuck on, dump its top
            // few frames via jt_ptr so we can see exactly which native/bytecode
            // it is blocked in without reaching a poll. SAFETY: jt_ptr is stable
            // for the thread's life; we only read frame metadata.
            let mut loc = String::new();
            if e.sync.get_state() == thread_state::IN_JAVA && *k != self_vm_id && e.jt_ptr != 0 {
                let jt = e.jt_ptr as *const super::jvm::JavaThread;
                let frames = unsafe { (*jt).debug_top_frames(4) };
                loc = format!(" thread_obj={:#x} top=[{}]", e.thread_obj, frames);
            }
            out.push_str(&format!(
                "  vm_id={} {}{} shutdown={} jt_ptr={:#x} thread_obj={:#x}{}\n",
                k,
                st,
                if *k == self_vm_id { " (COORD)" } else { "" },
                e.sync.is_shutdown(),
                e.jt_ptr,
                e.thread_obj,
                loc,
            ));
        }
        out
    }

    /// GC root collection: every registered Thread object ref, and the frame
    /// roots of every thread but the coordinator (HotSpot Threads::oops_do).
    /// Scanning all of them here, whatever their state, is what makes
    /// back-to-back collections safe: a thread still waking from the last one
    /// has frames that this one must update too.
    ///
    /// SAFETY: only valid while the caller holds a stopped world. `jt_ptr` is a
    /// stable address (the JavaThread is pinned for its lifetime and
    /// unregistered before drop), and each thread is parked or blocked in
    /// native until it gets its HeapAccess back, so its frames are stable.
    pub fn collect_gc_roots(&self, roots: &mut Vec<*mut ju4>, coord_vm_id: u64) {
        let mut threads = self.threads.lock().unwrap();
        for (vm_id, entry) in threads.iter_mut() {
            // Root the Thread-mirror oop as a VALUE (in place): the evacuator
            // rewrites entry.thread_obj to the mirror's post-move address, keeping
            // the unpark lookup (get_sync) valid without any rehash. The registry
            // KEY (vm_id) is move-stable, so it never shifts.
            if entry.thread_obj != 0 {
                roots.push(&mut entry.thread_obj as *mut ju4);
            }
            if *vm_id == coord_vm_id { continue; }
            if entry.jt_ptr != 0 {
                let jt = entry.jt_ptr as *mut super::jvm::JavaThread;
                // HotSpot make_parsable: retire this thread's TLAB so its unused
                // tail is a walkable dead-filler before the arena walk.
                unsafe { (*jt).retire_tlab_tail(); }
                let frame_roots = unsafe { (*jt).collect_frame_roots() };
                roots.extend(frame_roots);
            }
        }
    }

    /// Reset every registered thread's TLAB to empty AFTER a collection has
    /// evacuated + swapped the arena. Each thread's TLAB (top/end/start) still
    /// points into the now-dead from-space it was bump-allocating from; a TLAB
    /// must NEVER survive a collection pointing into evacuated space, or the next
    /// retire_tlab_tail filler-write / bump-alloc through the stale top stomps
    /// reclaimed memory (SIGBUS under mprotect; silent live-object corruption
    /// under reuse). Emptying forces the first post-GC allocation to refill from
    /// the NEW arena. Covers threads blocked IN_NATIVE (which never reach the
    /// per-thread reset in safepoint_park). Coordinator resets its OWN TLAB
    /// separately (it isn't in `jt_ptr` walkable state here). Must run STW,
    /// post-evacuation. 1:1 with HotSpot CollectedHeap::ensure_parsability
    /// re-initializing all TLABs after a collection.
    pub fn reset_all_tlabs(&self, coord_vm_id: u64) {
        let threads = self.threads.lock().unwrap();
        for (key, entry) in threads.iter() {
            if *key == coord_vm_id { continue; }
            if entry.jt_ptr != 0 {
                let jt = entry.jt_ptr as *mut super::jvm::JavaThread;
                unsafe { (*jt).tlab = super::arena::Tlab::empty(); }
            }
        }
    }

    /// Run `f` on every registered JavaThread except `coord_vm_id`. Only valid
    /// while the caller holds a stopped world (each thread is parked at a poll
    /// or blocked in native, so its frames and fields are stable).
    pub fn for_each_other_thread(&self, coord_vm_id: u64, mut f: impl FnMut(&mut super::jvm::JavaThread)) {
        let threads = self.threads.lock().unwrap();
        for (key, entry) in threads.iter() {
            if *key == coord_vm_id || entry.jt_ptr == 0 { continue; }
            f(unsafe { &mut *(entry.jt_ptr as *mut super::jvm::JavaThread) });
        }
    }

    /// ThreadsListEnumerator: the Thread objects of the live threads, oldest first. They
    /// can move at the caller's next poll.
    pub fn thread_objects(&self) -> Vec<ju4> {
        let threads = self.threads.lock().unwrap();
        let mut objects: Vec<_> = threads.iter().filter(|(_, e)| e.thread_obj != 0).map(|(id, e)| (*id, e.thread_obj)).collect();
        objects.sort_unstable();
        objects.into_iter().map(|(_, object)| object).collect()
    }

    /// DIAGNOSTIC (JVMCRAFT_STW_MISSED_ROOT_CHECK=1): a CONSERVATIVE full-frame
    /// scan of every non-coordinator thread, used only to detect frame slots the
    /// PRECISE oop map fails to mark (missed roots → the worldgen wild-ref crash).
    /// These slots are
    /// NEVER used to drive evacuation (a moving GC must not follow a conservative
    /// root); the collector only reads them post-evacuation to spot un-forwarded
    /// live from-space oops. Off any non-debug build path (empty caller vec).
    pub fn collect_conservative_frame_roots(&self, coord_vm_id: u64) -> Vec<*mut ju4> {
        let threads = self.threads.lock().unwrap();
        let mut roots = Vec::new();
        for (key, entry) in threads.iter() {
            if *key == coord_vm_id || entry.jt_ptr == 0 { continue; }
            let jt = entry.jt_ptr as *mut super::jvm::JavaThread;
            let frame_roots = unsafe { (*jt).collect_frame_roots_conservative() };
            roots.extend(frame_roots);
        }
        roots
    }

    /// DEBUG (JVMCRAFT_GC_OOPMAP_CHECK=1): run the precise-oop-map cross-check on
    /// EVERY non-coordinator thread's live frames (all are stopped during STW;
    /// each has a stable jt_ptr published at start). Returns (frames_checked,
    /// mismatches) summed across threads. Complements the coordinator's own check.
    pub fn oopmap_crosscheck_all(&self, coord_vm_id: u64) -> (usize, usize) {
        let threads = self.threads.lock().unwrap();
        let (mut checked, mut mismatches) = (0usize, 0usize);
        for (key, entry) in threads.iter() {
            if *key == coord_vm_id || entry.jt_ptr == 0 { continue; }
            let jt = entry.jt_ptr as *mut super::jvm::JavaThread;
            let (c, m) = unsafe { (*jt).gc_oopmap_crosscheck() };
            checked += c;
            mismatches += m;
        }
        (checked, mismatches)
    }

    /// Signal all threads to shut down. Threads hold Arc<VmState> so shared
    /// state stays alive until they exit. No join needed — Arc prevents UAF.
    pub fn shutdown_all(&self) {
        let threads = self.threads.lock().unwrap();
        for entry in threads.values() {
            entry.sync.request_shutdown();
        }
    }

    /// Wait until no non-daemon thread is left, including those started by the
    /// threads we wait for (a child's handle is added before its parent ends).
    pub fn join_all(&self) {
        loop {
            let handle = self.handles.lock().unwrap().pop();
            if let Some(handle) = handle { let _ = handle.join(); continue; }
            let mut attached = self.attached.lock().unwrap();
            if *attached == 0 && self.handles.lock().unwrap().is_empty() { return; }
            // They can start threads.
            while *attached != 0 { attached = self.detached.wait(attached).unwrap(); }
        }
    }

    /// Join every spawned thread, but wait at most `timeout` total. std has no
    /// timed join, so we hand the handles to a detached joiner thread and wait on
    /// a condvar with a deadline: if the joiner finishes in time, all daemons
    /// exited cleanly; if it doesn't (a genuinely-stuck busy-loop daemon), we
    /// return anyway and let the joiner (and the stuck thread) outlive us rather
    /// than hang the caller. Used by Drop for JVM so a test's daemons are
    /// quiescent before the next test's JVM starts, without risking a suite hang.
    pub fn join_all_timeout(&self, timeout: Duration) {
        let mut handles: Vec<_> = self.handles.lock().unwrap().drain(..).collect();
        // Include daemon handles: at VM teardown we MUST wait for daemons too, or
        // a lingering Reference-handler/Common-Cleaner keeps running GC and races
        // the next VM in this process. (join_all — the DestroyJavaVM path — still
        // ignores daemons; only this teardown join waits on them.)
        handles.extend(self.daemon_handles.lock().unwrap().drain(..));
        if handles.is_empty() { return; }
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let done2 = Arc::clone(&done);
        // Detached joiner: joins all handles, then flags completion.
        std::thread::Builder::new()
            .name("jvm-drop-joiner".into())
            .spawn(move || {
                for h in handles { let _ = h.join(); }
                let (m, cv) = &*done2;
                *m.lock().unwrap() = true;
                cv.notify_all();
            })
            .ok();
        let (m, cv) = &*done;
        let mut finished = m.lock().unwrap();
        let deadline = std::time::Instant::now() + timeout;
        while !*finished {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() { break; }
            let (g, to) = cv.wait_timeout(finished, remaining).unwrap();
            finished = g;
            if to.timed_out() { break; }
        }
    }
}

#[cfg(test)]
mod unpark_tests {
    use super::*;

    /// REGRESSION (cross-thread lost wakeup): an `Unsafe.unpark` that arrives for a
    /// thread the registry can't currently resolve — the classic case being an
    /// unpark issued BEFORE the target registers — must NOT be lost. HotSpot records
    /// the permit on the target's Parker regardless of order, so the target's next
    /// park returns immediately. The old native did `get_sync(ref).map(unpark)` and
    /// silently DROPPED the permit on a miss → park() blocks forever (the worldgen
    /// chunk-completion stall class).
    ///
    /// After the fix (`unpark_by_ref` defers the permit + `register` flushes it),
    /// the permit survives. A watchdog turns a regressed hang into a clean failure.
    #[test]
    fn test_unpark_before_register_is_not_lost() {
        let reg = Arc::new(ThreadRegistry::new());
        let sync = Arc::new(ThreadSync::new());
        let vm_id = 1u64;
        let thread_ref: ju4 = 0x1000; // the thread_obj this thread will register with

        // Unpark arrives BEFORE the thread registers — must be remembered.
        reg.unpark_by_ref(thread_ref);

        // Now the thread registers; the deferred permit must arm its Parker.
        reg.register(&crate::runtime::safepoint::WorldLock::new().lock_threads(), vm_id, thread_ref, sync.clone(), false);

        // The thread parks: it must return immediately (permit present), not hang.
        let sync2 = sync.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let h = std::thread::spawn(move || {
            sync2.parker.park(false, 0); // indefinite; returns iff a permit exists
            let _ = tx.send(());
        });
        let returned = rx.recv_timeout(Duration::from_secs(3)).is_ok();
        sync.parker.unpark(); // unstick the helper if it hung
        let _ = h.join();

        assert!(returned,
            "unpark-before-register was LOST: the permit did not survive to the \
             thread's park(), which blocked forever — a cross-thread lost wakeup. \
             HotSpot never drops an unpark.");
    }

    /// Also verify the normal (already-registered) path still delivers, and that a
    /// deferred permit is one-shot (not duplicated across two registers of the same
    /// ref — a re-registration must not spuriously pre-arm).
    #[test]
    fn test_unpark_registered_delivers_and_permit_is_oneshot() {
        let reg = Arc::new(ThreadRegistry::new());
        let sync = Arc::new(ThreadSync::new());
        reg.register(&crate::runtime::safepoint::WorldLock::new().lock_threads(), 7, 0x2000, sync.clone(), false);
        // Registered target: delivered directly, park returns.
        reg.unpark_by_ref(0x2000);
        sync.parker.park(false, 0); // consumes the permit; would hang if lost

        // A second park with no new unpark must NOT return (no leftover permit).
        let sync2 = sync.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let h = std::thread::spawn(move || { sync2.parker.park(false, 0); let _ = tx.send(()); });
        let spurious = rx.recv_timeout(Duration::from_millis(300)).is_ok();
        sync.parker.unpark(); // release the helper
        let _ = h.join();
        assert!(!spurious, "a spurious permit remained after the unpark was consumed");
    }
}
