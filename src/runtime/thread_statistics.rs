//! What each thread did and waits for (ThreadStatistics and ThreadService in services/threadService.cpp),
//! for java.lang.management

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::jvm::JavaThread;
use crate::utils::ju4;

/// ThreadService::_thread_monitoring_contention_enabled and its siblings: what is measured
pub(crate) static MONITORS_CONTENTION: AtomicBool = AtomicBool::new(false);
pub(crate) static MEASURES_CPU_TIME: AtomicBool = AtomicBool::new(true);
pub(crate) static MEASURES_ALLOCATION: AtomicBool = AtomicBool::new(true);

/// ThreadService::_exited_allocated_bytes
pub(crate) static EXITED_ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);

/// How often, and how long while that is measured
#[derive(Clone, Copy, Default)]
pub(crate) struct Waits { pub(crate) count: u64, pub(crate) time: Duration }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaitKind { Enter, Wait, Park, Sleep }

#[derive(Default)]
pub(crate) struct ThreadStatistics {
    /// The one of the operating system, once it runs.
    pub(crate) os_thread: Option<OsThread>,
    /// In buffers that it gave up, or outside of one.
    pub(crate) allocated_bytes: u64,
    pub(crate) enters: Waits,
    /// Object.wait and LockSupport.park
    pub(crate) waits: Waits,
    pub(crate) sleeps: Waits,
    /// Of the running wait, while times are measured
    started: Option<Instant>,
    /// current_pending_monitor and current_waiting_monitor: their objects, or 0. The collector updates them.
    pub(crate) pending_monitor: ju4,
    pub(crate) waiting_monitor: ju4,
}

#[derive(Clone, Copy)]
pub(crate) struct OsThread {
    pub(crate) id: std::thread::ThreadId,
    #[cfg(target_os = "linux")]
    pub(crate) native_id: i32,
    #[cfg(target_os = "linux")]
    clock: libc::clockid_t,
}

impl OsThread {
    pub(crate) fn current() -> OsThread {
        #[cfg(target_os = "linux")]
        let (native_id, clock) = {
            let mut clock = 0;
            // SAFETY: the running thread, and room for its clock.
            unsafe { libc::pthread_getcpuclockid(libc::pthread_self(), &mut clock); }
            (unsafe { libc::gettid() }, clock)
        };
        OsThread {
            id: std::thread::current().id(),
            #[cfg(target_os = "linux")]
            native_id,
            #[cfg(target_os = "linux")]
            clock,
        }
    }

    /// os::thread_cpu_time, in nanoseconds. The thread still runs.
    #[cfg(target_os = "linux")]
    pub(crate) fn cpu_time(&self, with_kernel: bool) -> Option<i64> {
        if with_kernel {
            let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: room for the time.
            return (unsafe { libc::clock_gettime(self.clock, &mut time) } == 0).then_some(time.tv_sec * 1_000_000_000 + time.tv_nsec);
        }
        // slow_thread_cpu_time
        let stat = std::fs::read_to_string(format!("/proc/self/task/{}/stat", self.native_id)).ok()?;
        let ticks: i64 = stat[stat.rfind(')')? + 1..].split_ascii_whitespace().nth(11)?.parse().ok()?;
        // SAFETY: sysconf has no conditions.
        Some(ticks * (1_000_000_000 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) }))
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn cpu_time(&self, _with_kernel: bool) -> Option<i64> { None }
}

impl ThreadStatistics {
    /// JavaThreadStatusChanger and its subclasses: a wait begins, of which the object is only known for monitors.
    pub(crate) fn begin(&mut self, kind: WaitKind, monitor: ju4) {
        match kind {
            WaitKind::Enter => self.pending_monitor = monitor,
            WaitKind::Wait => self.waiting_monitor = monitor,
            WaitKind::Park | WaitKind::Sleep => {}
        }
        self.waits_of(kind).count += 1;
        self.started = MONITORS_CONTENTION.load(Ordering::Relaxed).then(Instant::now);
    }

    pub(crate) fn end(&mut self, kind: WaitKind) {
        match kind {
            WaitKind::Enter => self.pending_monitor = 0,
            WaitKind::Wait => self.waiting_monitor = 0,
            WaitKind::Park | WaitKind::Sleep => {}
        }
        if let Some(started) = self.started.take() { self.waits_of(kind).time += started.elapsed(); }
    }

    fn waits_of(&mut self, kind: WaitKind) -> &mut Waits {
        match kind {
            WaitKind::Enter => &mut self.enters,
            WaitKind::Wait | WaitKind::Park => &mut self.waits,
            WaitKind::Sleep => &mut self.sleeps,
        }
    }

    /// reset_time_stat
    pub(crate) fn reset_times(&mut self) {
        for waits in [&mut self.enters, &mut self.waits, &mut self.sleeps] { waits.time = Duration::ZERO; }
        if self.started.is_some() { self.started = Some(Instant::now()); }
    }
}

impl JavaThread {
    /// Thread::cooked_allocated_bytes. Of another thread it is as of some moment.
    pub(crate) fn allocated_bytes(&self) -> u64 {
        // SAFETY: fields of a living thread.
        let (top, start) = unsafe { ((&raw const self.tlab.top).read_volatile() as u64, (&raw const self.tlab.start).read_volatile() as u64) };
        let in_buffer = if top > start && top - start <= (super::arena::MAX_TLAB_SLOTS * size_of::<super::types::Slot>()) as u64 { top - start } else { 0 };
        self.statistics.allocated_bytes + in_buffer
    }
}
