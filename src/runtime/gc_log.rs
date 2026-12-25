//! What -Xlog:gc* shows of a collection (HotSpot's GCTraceTime, GCTraceCPUTime and
//! SerialHeap::print_heap_change).

use super::memory_service::HeapPools;
use super::unified_logging::{is_enabled, log_info, Level, GC, GC_CPU, GC_HEAP, GC_START};
use std::time::Instant;

pub(super) struct CollectionLog {
    id: usize,
    title: String,
    before: HeapPools,
    start: Instant,
    /// In user and in kernel mode, if it is wanted.
    cpu: Option<[f64; 2]>,
}

/// The seconds that all threads of the process ran, in user and in kernel mode.
fn cpu_times() -> [f64; 2] {
    // SAFETY: plain data, which getrusage fills.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    [usage.ru_utime, usage.ru_stime].map(|t| t.tv_sec as f64 + t.tv_usec as f64 / 1e6)
}

const USED: usize = 1;
const COMMITTED: usize = 2;

/// HEAP_CHANGE_FORMAT, of some pools.
fn change(name: &str, before: &HeapPools, after: &HeapPools, pools: std::ops::Range<usize>) -> String {
    let sum = |heap: &HeapPools, what: usize| heap[pools.clone()].iter().map(|pool| pool[what]).sum::<usize>() >> 10;
    format!("{name}: {}K({}K)->{}K({}K)", sum(before, USED), sum(before, COMMITTED), sum(after, USED), sum(after, COMMITTED))
}

impl CollectionLog {
    pub(super) fn begin(id: usize, full: bool, cause: &str, before: HeapPools) -> Self {
        let title = format!("Pause {} ({cause})", if full { "Full" } else { "Young" });
        // GCTraceTimeLoggerImpl: only if the end shows, too.
        if is_enabled(Level::Info, GC) { log_info!(GC_START, "GC({id}) {title}"); }
        CollectionLog { id, title, before, start: Instant::now(), cpu: is_enabled(Level::Info, GC_CPU).then(cpu_times) }
    }

    pub(super) fn end(self, after: HeapPools) {
        let CollectionLog { id, title, before, start, cpu } = self;
        let took = start.elapsed();
        let parts = |name, pools| change(name, &before, &after, pools);
        log_info!(GC_HEAP, "GC({id}) {} {} {}", parts("DefNew", 0..2), parts("Eden", 0..1), parts("From", 1..2));
        log_info!(GC_HEAP, "GC({id}) {}", parts("Tenured", 2..3));
        let mib = |heap: &HeapPools, what: usize| heap.iter().map(|pool| pool[what]).sum::<usize>() >> 20;
        log_info!(GC, "GC({id}) {title} {}M->{}M({}M) {:.3}ms", mib(&before, USED), mib(&after, USED), mib(&after, COMMITTED), took.as_secs_f64() * 1e3);
        if let Some(cpu) = cpu {
            let now = cpu_times();
            log_info!(GC_CPU, "GC({id}) User={:.2}s Sys={:.2}s Real={:.2}s", now[0] - cpu[0], now[1] - cpu[1], took.as_secs_f64());
        }
    }
}
