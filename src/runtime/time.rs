//! The clocks of java.lang.System, for the interpreter and for compiled code (HotSpot's
//! os::javaTimeNanos and os::javaTimeMillis).

use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Milliseconds since the first call, for the VM's own measurements.
pub(crate) fn elapsed_millis() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn since_epoch() -> Duration { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() }

pub(crate) extern "C" fn nano_time() -> i64 { since_epoch().as_nanos() as i64 }
pub(crate) extern "C" fn current_time_millis() -> i64 { since_epoch().as_millis() as i64 }
