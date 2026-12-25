//! Java object locking, HotSpot's LM_LIGHTWEIGHT (JDK 23 default) as in
//! ObjectSynchronizer (runtime/synchronizer.cpp).
//!
//! An uncontended lock never touches an ObjectMonitor: monitorenter CASes the
//! object's lock bits (types::Oop::LOCK_MASK, the header word shared with the
//! identity hash) from UNLOCKED to FAST_LOCKED and pushes the object on the
//! thread's LockStack; monitorexit pops it and CASes the bits back. Recursive
//! locking of the object on top of the LockStack just pushes it again.
//!
//! Inflation to an ObjectMonitor (lock bits INFLATED, monitor in the
//! MonitorTable keyed by the object's address) happens on contention (the
//! contender inflates with an anonymous owner, which the fast-lock holder
//! claims on its next operation), on Object.wait, on unbalanced (non-top)
//! recursive exit, and when the LockStack is full. Monitors are never deflated
//! (HotSpot deflates asynchronously; once inflated an object here stays so).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use super::{vm_direct, JavaThread};
use crate::native::native_dispatcher::java_thread_status;
use crate::runtime::sync::{ObjectMonitor, Wakeup};
use crate::runtime::thread_statistics::WaitKind;
use crate::runtime::types::Oop;
use crate::utils::ju4;

impl JavaThread {
    /// monitorenter fast path (the interpreter's lightweight_lock): acquire
    /// `obj` if that needs no blocking. Returns `Some(monitor)` when the lock
    /// is held by another thread: the caller blocks in `monitor_enter_blocked`,
    /// which then owns it — the object is inflated by then.
    #[inline(always)]
    pub(crate) fn monitor_try_enter(&mut self, obj: ju4) -> Option<Arc<ObjectMonitor>> {
        if !self.lock_stack.is_full() {
            let w = Oop::mark_word(obj);
            let mark = w.load(Ordering::Relaxed);
            if mark & Oop::LOCK_MASK == Oop::UNLOCKED
                && w.compare_exchange(mark, mark | Oop::FAST_LOCKED, Ordering::Acquire, Ordering::Relaxed).is_ok()
            {
                self.lock_stack.push(obj);
                return None;
            }
        }
        self.monitor_enter_slow(obj)
    }

    /// ObjectMonitor::enter on a contended monitor: block (safepoint-safe)
    /// until this thread owns it. Thread.getState() reports BLOCKED meanwhile
    /// (JavaThreadBlockedOnMonitorEnterState). A collection may move objects.
    #[inline(never)]
    pub(crate) fn monitor_enter_blocked(&mut self, monitor: &ObjectMonitor, obj: ju4) {
        let old = self.set_thread_status(java_thread_status::BLOCKED_ON_MONITOR_ENTER);
        self.statistics.begin(WaitKind::Enter, obj);
        self.transition_to_native(true);
        monitor.enter();
        self.transition_from_native();
        self.statistics.end(WaitKind::Enter);
        self.set_thread_status(old);
    }

    /// ObjectSynchronizer::enter: enter_fast_impl, else inflate and enter
    /// the ObjectMonitor.
    #[inline(never)]
    fn monitor_enter_slow(&mut self, obj: ju4) -> Option<Arc<ObjectMonitor>> {
        if self.enter_fast_impl(obj) {
            return None;
        }
        let monitor = self.inflate(obj);
        if monitor.try_enter() { None } else { Some(monitor) }
    }

    /// ObjectSynchronizer::enter_fast_impl (LM_LIGHTWEIGHT).
    fn enter_fast_impl(&mut self, obj: ju4) -> bool {
        if self.lock_stack.is_full() {
            // Make room by inflating the least recently locked object (it has
            // the longest critical section).
            let bottom = self.lock_stack.bottom();
            self.inflate(bottom);
            debug_assert!(!self.lock_stack.is_full(), "must have made room here");
        }
        let w = Oop::mark_word(obj);
        let mut mark = w.load(Ordering::Acquire);
        while mark & Oop::LOCK_MASK == Oop::UNLOCKED {
            debug_assert!(!self.lock_stack.contains(obj), "thread must not already hold the lock");
            match w.compare_exchange(mark, mark | Oop::FAST_LOCKED, Ordering::Acquire, Ordering::Acquire) {
                Ok(_) => {
                    self.lock_stack.push(obj);
                    return true;
                }
                Err(m) => mark = m,
            }
        }
        mark & Oop::LOCK_MASK == Oop::FAST_LOCKED && self.lock_stack.try_recursive_enter(obj)
    }

    /// monitorexit fast path (lightweight_unlock). Returns false if the
    /// current thread doesn't hold `obj`: the caller throws
    /// IllegalMonitorStateException.
    #[inline(always)]
    #[must_use]
    pub(crate) fn monitor_exit(&mut self, obj: ju4) -> bool {
        let w = Oop::mark_word(obj);
        let mark = w.load(Ordering::Relaxed);
        if mark & Oop::LOCK_MASK == Oop::FAST_LOCKED && self.lock_stack.top_is(obj) {
            if self.lock_stack.top_two_are(obj) {
                self.lock_stack.pop();
                return true;
            }
            if w.compare_exchange(mark, mark & !Oop::LOCK_MASK, Ordering::Release, Ordering::Relaxed).is_ok() {
                self.lock_stack.pop();
                return true;
            }
        }
        self.monitor_exit_slow(obj)
    }

    /// ObjectSynchronizer::exit (LM_LIGHTWEIGHT).
    #[inline(never)]
    fn monitor_exit_slow(&mut self, obj: ju4) -> bool {
        let w = Oop::mark_word(obj);
        let mut mark = w.load(Ordering::Acquire);
        if mark & Oop::LOCK_MASK == Oop::FAST_LOCKED {
            if !self.lock_stack.contains(obj) {
                // Fast-locked by another thread.
                return false;
            }
            if self.lock_stack.try_recursive_exit(obj) {
                return true;
            }
            if !self.lock_stack.is_recursive(obj) {
                while mark & Oop::LOCK_MASK == Oop::FAST_LOCKED {
                    match w.compare_exchange(mark, mark & !Oop::LOCK_MASK, Ordering::Release, Ordering::Acquire) {
                        Ok(_) => {
                            let removed = self.lock_stack.remove(obj);
                            debug_assert!(removed == 1, "must not be recursive here");
                            return true;
                        }
                        // Inflated by a contender meanwhile: exit the monitor.
                        Err(m) => mark = m,
                    }
                }
            }
            // Recursive but not on top (unbalanced exit): inflate and let
            // ObjectMonitor::exit do the unlock.
        }
        if mark & Oop::LOCK_MASK == Oop::UNLOCKED {
            return false;
        }
        self.inflate(obj).exit()
    }

    /// ObjectSynchronizer::inflate_impl (LM_LIGHTWEIGHT): return `obj`'s
    /// ObjectMonitor, inflating it if needed. A monitor this thread holds by
    /// fast lock (on its LockStack) comes back owned by this thread with the
    /// same hold count, and the LockStack entries are dropped.
    pub(crate) fn inflate(&mut self, obj: ju4) -> Arc<ObjectMonitor> {
        let w = Oop::mark_word(obj);
        loop {
            let mark = w.load(Ordering::Acquire);
            let monitor = self.vm.monitor_table.get_monitor(obj);
            match mark & Oop::LOCK_MASK {
                Oop::INFLATED => {
                    if self.lock_stack.contains(obj) && monitor.is_owner_anonymous() {
                        let holds = self.lock_stack.count(obj);
                        if monitor.claim_anonymous(holds) {
                            self.lock_stack.remove(obj);
                        }
                    }
                    return monitor;
                }
                lock => {
                    let fast_locked = lock == Oop::FAST_LOCKED;
                    let own = fast_locked && self.lock_stack.contains(obj);
                    let holds = if own { self.lock_stack.count(obj) } else { 0 };
                    let installed = monitor.install(
                        || w.compare_exchange(mark, (mark & !Oop::LOCK_MASK) | Oop::INFLATED,
                                              Ordering::AcqRel, Ordering::Acquire).is_ok(),
                        fast_locked, own, holds);
                    if installed {
                        if own {
                            self.lock_stack.remove(obj);
                        }
                        return monitor;
                    }
                    // Interference: the lock state changed, retry.
                }
            }
        }
    }

    /// ObjectSynchronizer::current_thread_holds_lock.
    pub(crate) fn holds_lock(&self, obj: ju4) -> bool {
        let mark = Oop::mark_word(obj).load(Ordering::Acquire);
        match mark & Oop::LOCK_MASK {
            Oop::FAST_LOCKED => self.lock_stack.contains(obj),
            Oop::INFLATED => {
                let monitor = self.vm.monitor_table.get_monitor(obj);
                monitor.owned_by_current()
                    || (monitor.is_owner_anonymous() && self.lock_stack.contains(obj))
            }
            _ => false,
        }
    }

    /// ObjectSynchronizer::notify / notifyall. Returns false if the current
    /// thread doesn't hold `obj` (IllegalMonitorStateException).
    pub(crate) fn monitor_notify(&mut self, obj: ju4, all: bool) -> bool {
        let mark = Oop::mark_word(obj).load(Ordering::Acquire);
        if mark & Oop::LOCK_MASK == Oop::FAST_LOCKED && self.lock_stack.contains(obj) {
            // Not inflated, so there can't be any waiters.
            return true;
        }
        if !self.holds_lock(obj) {
            return false;
        }
        let monitor = self.inflate(obj);
        self.notify_waiters(&monitor, all);
        true
    }

    /// ObjectMonitor::notify and notifyAll. This thread owns the monitor.
    pub(crate) fn notify_waiters(&mut self, monitor: &ObjectMonitor, all: bool) {
        monitor.notify(all, |waiter| {
            // JavaThreadBlockedOnMonitorEnterState::wait_reenter_begin
            if let Some(thread) = vm_direct!(self, thread_registry).thread_obj(waiter) {
                self.set_status_of(thread, java_thread_status::BLOCKED_ON_MONITOR_ENTER);
            }
        });
    }

    /// ObjectMonitor::wait, by the owner. Returns whether it was interrupted, which has cleared the flag.
    pub(crate) fn monitor_wait(&mut self, obj: ju4, millis: i64) -> bool {
        if self.check_and_clear_interrupt() { return true; }
        // A fast lock held by this thread becomes an owned monitor with as many holds.
        let monitor = self.inflate(obj);
        self.set_thread_status(if millis == 0 { java_thread_status::IN_OBJECT_WAIT } else { java_thread_status::IN_OBJECT_WAIT_TIMED });
        self.statistics.begin(WaitKind::Wait, obj);
        let sync = self.sync.clone();
        // Before the look at the flag, or an interrupt in between would be lost.
        sync.wait_event.reset();
        let recursions = monitor.start_waiting(self.vm_id, sync.clone());
        let interrupted = self.is_interrupted();
        let vm_id = self.vm_id;
        let wakeup = self.blocking_native(true, || {
            if !interrupted && !sync.is_shutdown() {
                sync.wait_event.wait_for_permit((millis != 0).then(|| Duration::from_millis(millis as u64)));
            }
            monitor.stop_waiting(vm_id, recursions)
        });
        // The collector may have moved it.
        let obj = self.statistics.waiting_monitor;
        self.statistics.end(WaitKind::Wait);
        self.unwind_if_shut_down();
        if wakeup == Wakeup::Other {
            if !monitor.try_enter() { self.monitor_enter_blocked(&monitor, obj); }
            monitor.set_recursions(recursions);
        }
        self.set_thread_status(java_thread_status::RUNNABLE);
        // A notification has precedence over an interrupt.
        wakeup == Wakeup::Other && self.check_and_clear_interrupt()
    }
}
