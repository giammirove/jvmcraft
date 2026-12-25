//! The memory pools and their managers, for java.lang.management (HotSpot's memoryService.cpp, memoryPool.cpp,
//! memoryManager.cpp, lowMemoryDetector.cpp and gcNotifier.cpp), as with the Serial collector.

use std::collections::VecDeque;

use parking_lot::{Condvar, Mutex};

use super::time::elapsed_millis;

/// MemoryUsage::undefined_size
const UNDEFINED: i64 = -1;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct MemoryUsage { pub(crate) init: i64, pub(crate) used: i64, pub(crate) committed: i64, pub(crate) max: i64 }

pub(crate) struct Pool {
    pub(crate) name: &'static str,
    /// It has a threshold for its usage after a collection then, too.
    pub(crate) is_heap: bool,
    pub(crate) has_usage_threshold: bool,
}

const CODE_CACHE: usize = 0;
const METASPACE: usize = 4;
const CLASS_SPACE: usize = 5;
const POOL_COUNT: usize = 6;
/// The first of the heap: eden, a survivor space, the old generation.
pub(crate) const FIRST_OF_HEAP: usize = 1;

pub(crate) const POOLS: [Pool; POOL_COUNT] = [
    Pool { name: "CodeCache", is_heap: false, has_usage_threshold: true },
    Pool { name: "Eden Space", is_heap: true, has_usage_threshold: false },
    Pool { name: "Survivor Space", is_heap: true, has_usage_threshold: false },
    Pool { name: "Tenured Gen", is_heap: true, has_usage_threshold: true },
    Pool { name: "Metaspace", is_heap: false, has_usage_threshold: true },
    Pool { name: "Compressed Class Space", is_heap: false, has_usage_threshold: true },
];

pub(crate) struct Manager {
    pub(crate) name: &'static str,
    pub(crate) pools: &'static [usize],
    /// 0: young collections, 1: full ones. None: it doesn't collect.
    pub(crate) collector: Option<usize>,
}

pub(crate) const MANAGERS: [Manager; 4] = [
    Manager { name: "CodeCacheManager", pools: &[CODE_CACHE], collector: None },
    Manager { name: "Copy", pools: &[1, 2], collector: Some(0) },
    Manager { name: "MarkSweepCompact", pools: &[1, 2, 3], collector: Some(1) },
    Manager { name: "Metaspace Manager", pools: &[METASPACE, CLASS_SPACE], collector: None },
];
/// The first that collects.
pub(crate) const FIRST_COLLECTOR: usize = 1;

/// Of eden, a survivor space and the old generation (`Heap::pool_usage`).
pub(crate) type HeapPools = [[usize; 4]; 3];
pub(crate) type Usages = [MemoryUsage; POOL_COUNT];

/// MemoryPool::get_memory_usage of a pool that isn't in the heap.
pub(crate) fn non_heap_usage(pool: usize) -> MemoryUsage {
    let page = |bytes: usize| bytes.next_multiple_of(4096) as i64;
    if pool == CODE_CACHE {
        #[cfg(jit)]
        let (used, max) = crate::compiler::code::cache::usage();
        #[cfg(not(jit))]
        let (used, max) = (0, 0);
        return MemoryUsage { init: 0, used: used as i64, committed: page(used), max: max as i64 };
    }
    use crate::class_loader::class_space;
    // Metaspace includes the class space.
    let (used, max) = if pool == METASPACE {
        (class_space::metaspace_used(), super::arguments::flags().MaxMetaspaceSize.map_or(UNDEFINED, |max| max as i64))
    } else {
        let (used, max) = class_space::usage();
        (used, max as i64)
    };
    MemoryUsage { init: 0, used: used as i64, committed: page(used), max }
}

pub(crate) fn usages(heap: HeapPools) -> Usages {
    std::array::from_fn(|pool| if POOLS[pool].is_heap {
        let [init, used, committed, max] = heap[pool - FIRST_OF_HEAP].map(|bytes| bytes as i64);
        MemoryUsage { init, used, committed, max }
    } else { non_heap_usage(pool) })
}

/// Of a pool: for its usage at any time, or for that after a collection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind { Usage, Collection }

/// ThresholdSupport and SensorInfo
#[derive(Clone, Copy, Default)]
struct Sensor {
    high: i64,
    low: i64,
    /// The handle of the sun.management.Sensor, once there is one.
    object: Option<u32>,
    is_on: bool,
    pending_triggers: i32,
    pending_clears: i32,
    usage: MemoryUsage,
}

impl Sensor {
    fn is_enabled(&self) -> bool { self.object.is_some() && self.high != 0 }
    fn is_over_high(&self, usage: MemoryUsage) -> bool { self.high > 0 && usage.used >= self.high }
    fn is_below_low(&self, usage: MemoryUsage) -> bool { self.low > 0 && usage.used < self.low }

    /// SensorInfo::set_gauge_sensor_level: once each time that it crosses the threshold.
    fn set_gauge_level(&mut self, usage: MemoryUsage) {
        if self.is_over_high(usage) {
            if (!self.is_on && self.pending_triggers == 0) || self.pending_clears > 0 {
                self.pending_triggers += 1;
                self.usage = usage;
                self.pending_clears = 0;
            }
        } else if self.is_below_low(usage) && self.pending_clears == 0 && (self.is_on || self.pending_triggers > 0) {
            self.pending_clears += 1;
        }
    }
    /// SensorInfo::set_counter_sensor_level: at each collection after which it is above.
    fn set_counter_level(&mut self, usage: MemoryUsage) {
        if self.is_over_high(usage) {
            self.pending_triggers += 1;
            self.usage = usage;
            self.pending_clears = 0;
        } else if self.is_below_low(usage) && (self.is_on || self.pending_triggers > 0) {
            self.pending_clears += 1;
        }
    }
    fn has_pending_requests(&self) -> bool { self.pending_triggers > 0 || self.pending_clears > 0 }
}

/// What a `Sensor` is to be told: SensorInfo::process_pending_requests.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum SensorChange {
    Trigger { sensor: u32, count: i32, usage: MemoryUsage },
    Clear { sensor: u32, count: i32 },
}

/// GCStatInfo
#[derive(Clone, Copy, Default)]
pub(crate) struct GcStat { pub(crate) index: i64, pub(crate) start: i64, pub(crate) end: i64, pub(crate) before: Usages, pub(crate) after: Usages }

/// GCNotificationRequest
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) struct GcNotification { pub(crate) timestamp: i64, pub(crate) collector: usize, pub(crate) cause: &'static str, pub(crate) stat: GcStat }

#[cfg_attr(target_family = "wasm", allow(dead_code))]
impl GcNotification {
    pub(crate) fn action(&self) -> &'static str { ["end of minor GC", "end of major GC"][self.collector] }
}

struct PoolState { peak: MemoryUsage, after_collection: Option<MemoryUsage>, sensors: [Sensor; 2] }

impl PoolState {
    /// MemoryPool::record_peak_memory_usage
    fn record_peak(&mut self, usage: MemoryUsage) {
        // As in HotSpot, where the undefined size is the largest.
        let larger = |a: i64, b: i64| (a as u64).max(b as u64) as i64;
        self.peak = MemoryUsage { init: usage.init, used: larger(usage.used, self.peak.used), committed: larger(usage.committed, self.peak.committed), max: larger(usage.max, self.peak.max) };
    }
    /// LowMemoryDetector::detect_low_memory
    fn detect_low_memory(&mut self, usage: MemoryUsage) {
        let sensor = &mut self.sensors[Kind::Usage as usize];
        if sensor.is_enabled() { sensor.set_gauge_level(usage); }
    }
}

struct State { pools: [PoolState; POOL_COUNT], last: [GcStat; 2], current: GcStat, has_listeners: [bool; 2], notifications: VecDeque<GcNotification> }

const NO_USAGE: MemoryUsage = MemoryUsage { init: 0, used: 0, committed: 0, max: 0 };
const NO_SENSOR: Sensor = Sensor { high: 0, low: 0, object: None, is_on: false, pending_triggers: 0, pending_clears: 0, usage: NO_USAGE };
const NO_STAT: GcStat = GcStat { index: 0, start: 0, end: 0, before: [NO_USAGE; POOL_COUNT], after: [NO_USAGE; POOL_COUNT] };

/// Of the process, as the code and the class space are. Notification_lock, too.
static STATE: Mutex<State> = Mutex::new(State {
    pools: [const { PoolState { peak: NO_USAGE, after_collection: None, sensors: [NO_SENSOR; 2] } }; POOL_COUNT],
    last: [NO_STAT; 2],
    current: NO_STAT,
    has_listeners: [false; 2],
    notifications: VecDeque::new(),
});
static CHANGED: Condvar = Condvar::new();

impl State {
    fn has_pending_requests(&self) -> bool {
        !self.notifications.is_empty() || self.pools.iter().flat_map(|pool| &pool.sensors).any(Sensor::has_pending_requests)
    }
    fn notify(&self) { if self.has_pending_requests() { CHANGED.notify_all(); } }
}

/// MemoryService::gc_begin and GCMemoryManager::gc_begin. The world is stopped.
pub(crate) fn collection_begins(collector: usize, heap: HeapPools) {
    let usages = usages(heap);
    let mut state = STATE.lock();
    state.current = GcStat { index: state.last[collector].index + 1, start: elapsed_millis() as i64, before: usages, ..NO_STAT };
    for (pool, usage) in state.pools.iter_mut().zip(usages) { pool.record_peak(usage); }
}

/// GCMemoryManager::gc_end and MemoryService::track_memory_usage
pub(crate) fn collection_ends(collector: usize, cause: &'static str, heap: HeapPools) {
    let usages = usages(heap);
    let mut state = STATE.lock();
    let stat = GcStat { end: elapsed_millis() as i64, after: usages, ..state.current };
    for &pool in MANAGERS[FIRST_COLLECTOR + collector].pools {
        state.pools[pool].after_collection = Some(usages[pool]);
        let sensor = &mut state.pools[pool].sensors[Kind::Collection as usize];
        if sensor.is_enabled() { sensor.set_counter_level(usages[pool]); }
    }
    state.last[collector] = stat;
    if state.has_listeners[collector] {
        state.notifications.push_back(GcNotification { timestamp: super::time::current_time_millis(), collector, cause, stat });
    }
    for (pool, usage) in state.pools.iter_mut().zip(usages) {
        pool.record_peak(usage);
        pool.detect_low_memory(usage);
    }
    state.notify();
}

/// MemoryService::track_code_cache_memory_usage and track_metaspace_memory_usage: it has grown.
fn track(pools: &[usize]) {
    for &pool in pools {
        let usage = non_heap_usage(pool);
        let mut state = STATE.lock();
        state.pools[pool].record_peak(usage);
        state.pools[pool].detect_low_memory(usage);
        state.notify();
    }
}
#[cfg(jit)]
pub(crate) fn track_code_cache() { track(&[CODE_CACHE]); }
pub(crate) fn track_metaspace() { track(&[METASPACE, CLASS_SPACE]); }

/// MemoryPool::get_peak_memory_usage
pub(crate) fn peak_usage(pool: usize, usage: MemoryUsage) -> MemoryUsage {
    let mut state = STATE.lock();
    state.pools[pool].record_peak(usage);
    state.pools[pool].peak
}
pub(crate) fn reset_peak_usage(pool: usize, usage: MemoryUsage) { STATE.lock().pools[pool].peak = usage; }

/// MemoryPool::get_last_collection_usage. `usage`: that of now, for its limits.
pub(crate) fn collection_usage(pool: usize, usage: MemoryUsage) -> Option<MemoryUsage> {
    POOLS[pool].is_heap.then(|| STATE.lock().pools[pool].after_collection.unwrap_or(MemoryUsage { used: 0, committed: 0, ..usage }))
}

/// setUsageThreshold0 and setCollectionThreshold0, and jmm_SetPoolThreshold: the high and the low one.
pub(crate) fn set_threshold(pool: usize, kind: Kind, threshold: i64, usage: MemoryUsage) {
    let mut state = STATE.lock();
    let sensor = &mut state.pools[pool].sensors[kind as usize];
    let is_new = (sensor.high, sensor.low) != (threshold, threshold);
    (sensor.high, sensor.low) = (threshold, threshold);
    // The other one counts from the next collection on.
    if kind == Kind::Usage && is_new {
        state.pools[pool].detect_low_memory(usage);
        state.notify();
    }
}

/// jmm_SetPoolSensor. Returns the handle of the one before.
pub(crate) fn set_sensor(pool: usize, kind: Kind, object: u32) -> Option<u32> { STATE.lock().pools[pool].sensors[kind as usize].object.replace(object) }

/// GCMemoryManager::get_last_gc_stat
pub(crate) fn last_collection(collector: usize) -> Option<GcStat> { Some(STATE.lock().last[collector]).filter(|stat| stat.index != 0) }

/// jmm_SetGCNotificationEnabled
pub(crate) fn enable_notifications(collector: usize, is_enabled: bool) { STATE.lock().has_listeners[collector] = is_enabled; }

/// Of the thread for notifications: wait until there is something to do.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn wait_for_requests() -> (Vec<SensorChange>, Option<GcNotification>) {
    let mut state = STATE.lock();
    while !state.has_pending_requests() { CHANGED.wait(&mut state); }
    let mut changes = vec![];
    for sensor in state.pools.iter_mut().flat_map(|pool| &mut pool.sensors).filter(|sensor| sensor.has_pending_requests()) {
        let count = std::mem::take(&mut sensor.pending_triggers);
        sensor.is_on = std::mem::take(&mut sensor.pending_clears) == 0;
        let Some(object) = sensor.object else { continue };
        changes.push(if sensor.is_on { SensorChange::Trigger { sensor: object, count, usage: sensor.usage } } else { SensorChange::Clear { sensor: object, count } });
    }
    (changes, state.notifications.pop_front())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(used: i64) -> MemoryUsage { MemoryUsage { used, ..NO_USAGE } }

    #[test]
    fn test_gauge_is_triggered_once_per_crossing() {
        let mut sensor = Sensor { high: 10, low: 10, object: Some(1), ..NO_SENSOR };
        for used in [5, 10, 20] { sensor.set_gauge_level(usage(used)); }
        assert_eq!((sensor.pending_triggers, sensor.pending_clears, sensor.usage.used), (1, 0, 10));
        sensor.set_gauge_level(usage(3));
        assert_eq!((sensor.pending_triggers, sensor.pending_clears), (1, 1));
        sensor.set_gauge_level(usage(12));
        assert_eq!((sensor.pending_triggers, sensor.pending_clears), (2, 0));
    }

    #[test]
    fn test_counter_is_triggered_at_each_collection() {
        let mut sensor = Sensor { high: 10, low: 10, object: Some(1), ..NO_SENSOR };
        for used in [10, 20, 30] { sensor.set_counter_level(usage(used)); }
        assert_eq!((sensor.pending_triggers, sensor.usage.used), (3, 30));
    }

    #[test]
    fn test_undefined_is_the_largest_peak() {
        let mut pool = PoolState { peak: NO_USAGE, after_collection: None, sensors: [NO_SENSOR; 2] };
        pool.record_peak(MemoryUsage { init: 0, used: 7, committed: 9, max: UNDEFINED });
        pool.record_peak(MemoryUsage { init: 0, used: 5, committed: 10, max: UNDEFINED });
        assert_eq!(pool.peak, MemoryUsage { init: 0, used: 7, committed: 10, max: UNDEFINED });
    }
}
