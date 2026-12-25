//! Heap sizing ergonomics and the shared state of the garbage collector. The
//! collector itself is in `copygc`, driven by `Heap::collect`.

use super::arguments::{flags, is_given};

const M: usize = 1024 * 1024;
const G: usize = 1024 * M;

/// os::physical_memory (Linux): physical pages * page size.
#[cfg(target_pointer_width = "32")]
pub(crate) fn memory_of_host() -> usize { 4 * (G - 1) }

#[cfg(target_pointer_width = "64")]
pub(crate) fn memory_of_host() -> usize {
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if pages <= 0 || page <= 0 { return 4 * G; }
    pages as usize * page as usize
}

/// os::physical_memory: what the container may use, or all there is.
fn physical_memory() -> usize {
    #[cfg(target_os = "linux")]
    if let Some(limit) = super::os_container::memory_limit() { return limit; }
    memory_of_host()
}

/// The memory heap ergonomics size against (Arguments::set_heap_size): MaxRAM, or all there is,
/// but at most MaxRAM's x86_64 default of 128 GB unless a percentage is given.
pub(crate) fn ergo_phys_mem() -> usize {
    if let Some(size) = flags().MaxRAM { return size; }
    let has_percentage = ["MaxRAMPercentage", "MinRAMPercentage", "InitialRAMPercentage"].into_iter().any(is_given);
    physical_memory().min(if has_percentage { usize::MAX } else { 128usize.saturating_mul(G) })
}

fn percentage_of(size: usize, percentage: f64) -> usize { (size as f64 * percentage / 100.0) as usize }

/// HotSpot's default MaxHeapSize flag value, ScaleForWordSize(96*M) on LP64.
const DEFAULT_MAX_HEAP_SIZE: usize = 96 * M * 13 / 10;

/// Arguments::max_heap_for_compressed_oops. The addresses compressed references
/// reach (64 GB less HeapBaseMinAddress) have to hold two ranges of the maximum
/// size and a bit more, for the young and for the old generation.
#[cfg(target_pointer_width = "64")]
const MAX_COMPRESSED_HEAP: usize = 28 * G;
#[cfg(target_pointer_width = "32")]
const MAX_COMPRESSED_HEAP: usize = G + G / 2;

/// Maximum heap: -Xmx if set, else HotSpot's ergonomic
/// MaxHeapSize (Arguments::set_heap_size): MaxRAMPercentage (25%) of
/// physical memory — MinRAMPercentage (50%) on machines so small that is
/// below the default MaxHeapSize — limited to MAX_COMPRESSED_HEAP.
pub fn gc_threshold() -> usize {
    static MAX: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MAX.get_or_init(|| {
        if let Some(v) = flags().MaxHeapSize {
            if v > MAX_COMPRESSED_HEAP {
                eprintln!("Invalid maximum heap size: {} MB exceeds the maximum with compressed references, {} MB",
                    v / M, MAX_COMPRESSED_HEAP / M);
                std::process::exit(1);
            }
            return v;
        }
        // `cargo test` runs a VM per thread in one process, and all their heaps
        // share the address range of compressed references.
        if cfg!(test) { return 512 * M; }
        let phys = ergo_phys_mem();
        let reasonable_min = percentage_of(phys, flags().MinRAMPercentage);
        let reasonable_max = if reasonable_min < DEFAULT_MAX_HEAP_SIZE {
            reasonable_min
        } else {
            percentage_of(phys, flags().MaxRAMPercentage).max(DEFAULT_MAX_HEAP_SIZE)
        };
        reasonable_max.max(flags().InitialHeapSize.unwrap_or(0)).min(MAX_COMPRESSED_HEAP)
    })
}

/// The initial heap size: -Xms if set, else HotSpot's
/// ergonomic InitialHeapSize: InitialRAMPercentage (1.5625%) of physical memory,
/// at least OldSize + NewSize (ScaleForWordSize(4M + 1M)), at most -Xmx.
pub(crate) fn initial_heap_size(max: usize) -> usize {
    let want = flags().InitialHeapSize.unwrap_or_else(|| {
            let reasonable_minimum = 5 * M * 13 / 10;
            percentage_of(ergo_phys_mem(), flags().InitialRAMPercentage).max(reasonable_minimum)
        });
    want.min(max)
}

/// What a collection is asked for (HotSpot's `full` and `clear_all_soft_refs`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Collection {
    Young,
    Full,
    /// The last one before an OutOfMemoryError: soft references go too.
    FullClearingSoftReferences,
}

/// GCCause
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause { AllocationFailure, SystemGc, ScavengeALot, FullGcALot, WhiteBoxYoungGc, WhiteBoxFullGc }

impl Cause {
    /// GCCause::to_string
    pub(crate) fn name(self) -> &'static str {
        match self {
            Cause::AllocationFailure => "Allocation Failure",
            Cause::SystemGc => "System.gc()",
            Cause::ScavengeALot => "ScavengeAlot",
            Cause::FullGcALot => "FullGCAlot",
            Cause::WhiteBoxYoungGc => "WhiteBox Initiated Young GC",
            Cause::WhiteBoxFullGc => "WhiteBox Initiated Full GC",
        }
    }
}

/// Shared GC state: when to collect, and counters.
pub struct GcState {
    /// Eden usage in bytes at which the next safepoint poll collects: eden's
    /// capacity.
    pub threshold: usize,
    /// The heap maximum in bytes (-Xmx).
    pub max: usize,
    /// Collections performed (SerialHeap::total_collections), and how many of
    /// them were full.
    pub gc_count: usize,
    pub full_count: usize,
    /// How long they took: the young ones, and the full ones.
    pub times: [std::time::Duration; 2],
    /// How many of the full ones cleared all soft references.
    pub clear_count: usize,
    /// CollectedHeap::used_at_last_gc: after the last full collection, in bytes.
    pub used_at_last_gc: usize,
    /// ReferenceProcessor::_soft_ref_timestamp_clock, in milliseconds.
    pub soft_reference_clock: i64,
    /// -XX:+ScavengeALot: a young collection at every safepoint poll;
    /// -XX:+FullGCALot: a full one.
    pub stress: bool,
    pub stress_full: bool,
    /// Collect wherever a thread could have to wait, and so find a collection done
    /// (`JavaThread::may_collect`): with either of these, or alone with -XX:+ScavengeWaitsALot, which is
    /// cheap enough for the whole test suite.
    pub stress_waits: bool,
    /// Collect at every poll and allocation of compiled code: with either of these,
    /// or alone with -XX:+ScavengeCompiledALot.
    #[cfg(jit)]
    pub stress_compiled: bool,
    /// -XX:+VerifyBeforeGC: check the remembered set before every collection.
    pub verify_before: bool,
    /// -XX:+VerifyAfterGC: check the heap after it.
    pub verify_after: bool,
}

impl GcState {
    pub fn new(eden_capacity: usize) -> Self {
        let stress_full = flags().FullGCALot;
        let stress = stress_full || flags().ScavengeALot;
        // Initialize the diagnostic toggles once at startup.
        super::arena::init_diagnostics();
        Self {
            threshold: eden_capacity,
            max: gc_threshold(),
            gc_count: 0,
            full_count: 0,
            times: Default::default(),
            clear_count: 0,
            used_at_last_gc: 0,
            soft_reference_clock: 0,
            stress,
            stress_full,
            stress_waits: stress || flags().ScavengeWaitsALot,
            #[cfg(jit)]
            stress_compiled: stress || flags().ScavengeCompiledALot,
            verify_before: flags().VerifyBeforeGC,
            verify_after: flags().VerifyAfterGC,
        }
    }
}
