//! sun.management.ThreadImpl (ThreadImpl.c, and jmm_* in services/management.cpp)

use std::sync::atomic::Ordering;

use color_eyre::eyre::Result;

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::{vm, vm_direct, JavaThread};
use crate::runtime::thread_service::DumpOptions;
use crate::runtime::thread_statistics::{EXITED_ALLOCATED_BYTES, MEASURES_ALLOCATION, MEASURES_CPU_TIME, MONITORS_CONTENTION};
use crate::runtime::types::Slot;
use crate::utils::ju4;

/// What a thread is asked for: -1 if it can't tell.
type Measure = fn(&JavaThread) -> i64;

const TOTAL_CPU_TIME: Measure = |thread| thread.statistics.os_thread.and_then(|os| os.cpu_time(true)).unwrap_or(-1);
const USER_CPU_TIME: Measure = |thread| thread.statistics.os_thread.and_then(|os| os.cpu_time(false)).unwrap_or(-1);
const ALLOCATED_BYTES: Measure = |thread| thread.allocated_bytes() as i64;

impl JavaThread {
    pub(super) fn lookup_thread_impl(name: &str) -> Option<NativeFn> {
        Some(match name {
            "getThreads" => |jt, _, _, _, _| jt.live_platform_threads().map(Slot::obj_ref),
            "getThreadInfo1" => |jt, args, _, _, _| jt.get_thread_infos(args),
            "dumpThreads0" => |jt, args, _, _, _| {
                let [ids, monitors, synchronizers, max_depth] = [0, 1, 2, 3].map(|i| args.params[i]);
                let ids = if ids.as_ref() == 0 { None } else { Some(jt.thread_ids(ids.as_ref())?) };
                let options = DumpOptions { max_depth: usize::try_from(max_depth.as_int()).ok(), monitors: monitors.as_int() != 0, synchronizers: synchronizers.as_int() != 0 };
                jt.dump_thread_infos(ids.as_deref(), options, true).map(Slot::obj_ref)
            },
            "getThreadTotalCpuTime0" => |jt, args, _, _, _| jt.measure_thread(args, TOTAL_CPU_TIME),
            "getThreadTotalCpuTime1" => |jt, args, _, _, _| jt.measure_threads(args, TOTAL_CPU_TIME),
            "getThreadUserCpuTime0" => |jt, args, _, _, _| jt.measure_thread(args, USER_CPU_TIME),
            "getThreadUserCpuTime1" => |jt, args, _, _, _| jt.measure_threads(args, USER_CPU_TIME),
            "getThreadAllocatedMemory0" => |jt, args, _, _, _| jt.measure_thread(args, ALLOCATED_BYTES),
            "getThreadAllocatedMemory1" => |jt, args, _, _, _| jt.measure_threads(args, ALLOCATED_BYTES),
            "getTotalThreadAllocatedMemory" => |jt, _, _, _, _| {
                let living: u64 = vm_direct!(jt, thread_registry).with_threads(|threads| {
                    // SAFETY: they can't end while the list is locked.
                    threads.iter().map(|&(_, thread)| unsafe { &*thread }.allocated_bytes()).sum()
                });
                Ok(Slot::long((EXITED_ALLOCATED_BYTES.load(Ordering::Relaxed) + living) as i64))
            },
            "setThreadCpuTimeEnabled0" => |_, args, _, _, _| { MEASURES_CPU_TIME.store(args.params[0].as_int() != 0, Ordering::Relaxed); Ok(Slot::NONE) },
            "setThreadAllocatedMemoryEnabled0" => |_, args, _, _, _| { MEASURES_ALLOCATION.store(args.params[0].as_int() != 0, Ordering::Relaxed); Ok(Slot::NONE) },
            "setThreadContentionMonitoringEnabled0" => |_, args, _, _, _| { MONITORS_CONTENTION.store(args.params[0].as_int() != 0, Ordering::Relaxed); Ok(Slot::NONE) },
            "findMonitorDeadlockedThreads0" => |jt, _, _, _, _| jt.find_deadlocks(false).map(Slot::obj_ref),
            "findDeadlockedThreads0" => |jt, _, _, _, _| jt.find_deadlocks(true).map(Slot::obj_ref),
            "resetPeakThreadCount0" => |jt, _, _, _, _| { vm_direct!(jt, thread_registry).reset_peak(); Ok(Slot::NONE) },
            "resetContentionTimes0" => |jt, args, _, _, _| jt.reset_contention_times(args.params[0].as_long()),
            _ => return None,
        })
    }

    /// jmm_GetThreadInfo
    fn get_thread_infos(&mut self, args: &NativeArgs) -> Result<Slot> {
        let [ids, max_depth, infos] = [0, 1, 2].map(|i| args.params[i]);
        let _scope = self.scratch_scope();
        let infos = self.gc_root(infos.as_ref());
        let ids = self.thread_ids(ids.as_ref())?;
        let options = DumpOptions { max_depth: usize::try_from(max_depth.as_int()).ok(), monitors: false, synchronizers: false };
        let found = self.dump_thread_infos(Some(&ids), options, false)?;
        if self.has_pending() { return Ok(Slot::NONE); }
        let (from, to) = (vm!(self, heap).get_array_view(found)?, vm!(self, heap).get_array_view(infos.get())?);
        if from.len() != to.len() {
            let message = "The length of the given ThreadInfo array does not match the length of the given array of thread IDs";
            return Err(self.throw_exception_msg("java/lang/IllegalArgumentException", message).into());
        }
        for i in 0..from.len() { to.set(i, from.get(i)?)?; }
        Ok(Slot::NONE)
    }

    /// jmm_GetThreadCpuTimeWithKind and jmm_GetOneThreadAllocatedMemory. 0: the running thread
    fn measure_thread(&mut self, args: &NativeArgs, measure: Measure) -> Result<Slot> {
        let id = args.params[0].as_long();
        if id < 0 { return Err(self.throw_exception_msg("java/lang/IllegalArgumentException", "Invalid thread ID").into()); }
        if id == 0 { return Ok(Slot::long(measure(self))); }
        Ok(Slot::long(self.with_thread_of_id(id, |thread| measure(thread)).unwrap_or(-1)))
    }

    /// jmm_GetThreadCpuTimesWithKind and jmm_GetThreadAllocatedMemory: the result of a thread that doesn't run stays.
    fn measure_threads(&mut self, args: &NativeArgs, measure: Measure) -> Result<Slot> {
        let _scope = self.scratch_scope();
        let results: ju4 = args.params[1].as_ref();
        let results = self.gc_root(results);
        let ids = self.thread_ids(args.params[0].as_ref())?;
        if vm!(self, heap).get_array_view(results.get())?.len() != ids.len() {
            let message = "The length of the given long array does not match the length of the given array of thread IDs";
            return Err(self.throw_exception_msg("java/lang/IllegalArgumentException", message).into());
        }
        for (i, id) in ids.into_iter().enumerate() {
            if let Some(value) = self.with_thread_of_id(id, |thread| measure(thread)) {
                vm!(self, heap).get_array_view(results.get())?.set(i, Slot::long(value))?;
            }
        }
        Ok(Slot::NONE)
    }

    /// jmm_ResetStatistic. 0: of all threads
    fn reset_contention_times(&mut self, id: i64) -> Result<Slot> {
        if id < 0 { return Err(self.alloc_exception("java/lang/IllegalArgumentException").into()); }
        // The threads count while they run.
        self.at_safepoint(|jt| {
            let threads = vm_direct!(jt, thread_registry).with_threads(|threads| threads.to_vec());
            for (object, thread) in threads {
                // SAFETY: the threads are stopped.
                if id == 0 || jt.thread_id(object) == Some(id) { unsafe { (*thread).statistics.reset_times(); } }
            }
        });
        Ok(Slot::NONE)
    }
}
