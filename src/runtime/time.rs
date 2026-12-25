//! The clocks of java.lang.System, for the interpreter and for compiled code (HotSpot's
//! os::javaTimeNanos and os::javaTimeMillis).

use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Since the first call.
pub(crate) fn uptime() -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

pub(crate) fn elapsed_millis() -> u64 { uptime().as_millis() as u64 }

static INIT_DONE_MILLIS: OnceLock<i64> = OnceLock::new();

/// Management::record_vm_init_completed
pub(crate) fn record_init_done() { INIT_DONE_MILLIS.get_or_init(|| since_epoch().as_millis() as i64); }

/// Management::vm_init_done_time
pub(crate) fn init_done_millis() -> i64 { *INIT_DONE_MILLIS.get_or_init(|| since_epoch().as_millis() as i64) }

pub(crate) fn since_epoch() -> Duration { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() }

/// Unlike the time of day, nobody sets this clock, so it never goes back.
pub(crate) extern "C" fn nano_time() -> i64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    debug_assert_eq!(status, 0);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32).as_nanos() as i64
}
pub(crate) extern "C" fn current_time_millis() -> i64 { since_epoch().as_millis() as i64 }
