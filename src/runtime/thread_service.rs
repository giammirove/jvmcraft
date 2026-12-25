//! Snapshots of the threads, their locks and deadlocks (services/threadService.cpp, and VM_ThreadDump and
//! VM_FindDeadlocks in runtime/vmOperations.cpp), for java.lang.management

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use color_eyre::eyre::Result;

use super::jvm::{vm, vm_direct, vm_mut, GcRoot, JavaThread};
use super::oopmap::cp_adapter::monitors_at;
use super::thread_statistics::{Waits, MONITORS_CONTENTION};
use super::types::{self, Oop, Slot, WellKnownField};
use super::vframe::VFrame;
use crate::class_loader::methods::MethodInfo;
use crate::native::native_dispatcher::java_thread_status as status;
use crate::utils::ju4;

const SYNCHRONIZER: &str = "java/util/concurrent/locks/AbstractOwnableSynchronizer";
const THREAD_INFO: &str = "java/lang/management/ThreadInfo";
/// JMM_THREAD_STATE_FLAG_NATIVE
const IN_NATIVE: i32 = 0x0040_0000;

/// What a dump contains.
#[derive(Clone, Copy)]
pub(crate) struct DumpOptions {
    /// None: all frames
    pub(crate) max_depth: Option<usize>,
    pub(crate) monitors: bool,
    pub(crate) synchronizers: bool,
}

/// ThreadSnapshot. The objects are roots of the thread that made it.
struct ThreadSnapshot {
    thread: GcRoot,
    status: i32,
    blocker: GcRoot,
    blocker_owner: GcRoot,
    enters: Waits,
    waits: Waits,
    frames: Vec<(*const MethodInfo, usize)>,
    /// And the depth of their frame, or -1 if native code locked them
    monitors: Vec<(GcRoot, i32)>,
    synchronizers: Vec<GcRoot>,
}

type Threads = [(ju4, *mut JavaThread)];

/// What the stopped threads have locked.
struct Locks<'a> {
    threads: &'a Threads,
    /// Of inflated monitors, by their object
    owners: HashMap<ju4, ju4>,
}

impl JavaThread {
    /// Runs `f` while all threads are stopped, and their TLABs retired.
    fn with_stopped_threads<T>(&mut self, f: impl FnOnce(&mut JavaThread, &Threads) -> T) -> T {
        self.at_safepoint(|jt| {
            let threads = vm_direct!(jt, thread_registry).with_threads(|threads| threads.to_vec());
            f(jt, &threads)
        })
    }

    fn is_virtual_thread(&mut self, thread: ju4) -> bool { self.is_instance_of(thread, "java/lang/BaseVirtualThread").unwrap_or(false) }

    /// jmm_DumpThreads and jmm_GetThreadInfo: an array of ThreadInfo, with null for threads that don't run.
    /// `ids`: None for all threads
    pub(crate) fn dump_thread_infos(&mut self, ids: Option<&[i64]>, options: DumpOptions, has_locks: bool) -> Result<ju4> {
        self.init_class("java/lang/StackTraceElement")?;
        self.init_class(THREAD_INFO)?;
        // So that the search for them doesn't load a class in the safepoint.
        if options.synchronizers { self.init_class(SYNCHRONIZER)?; }
        self.init_class("java/lang/BaseVirtualThread")?;
        let _scope = self.scratch_scope();
        let snapshots = self.with_stopped_threads(|jt, threads| jt.take_snapshots(threads, ids, options));
        let count = snapshots.len();
        let array = vm!(self, heap).alloc_array(THREAD_INFO, vec![Slot::NULL; count], count)?;
        let array = self.gc_root(array);
        for (i, snapshot) in snapshots.iter().enumerate() {
            let Some(snapshot) = snapshot else { continue };
            let info = self.new_thread_info(snapshot, options, has_locks)?;
            if self.has_pending() { return Ok(0); }
            vm!(self, heap).get_array_view(array.get())?.set(i, Slot::obj_ref(info))?;
        }
        Ok(array.get())
    }

    /// VM_ThreadDump::doit
    fn take_snapshots(&mut self, threads: &Threads, ids: Option<&[i64]>, options: DumpOptions) -> Vec<Option<ThreadSnapshot>> {
        let locks = Locks { threads, owners: self.monitor_owners(threads) };
        let synchronizers = if options.synchronizers { self.owned_synchronizers(threads) } else { vec![] };
        let selected: Vec<Option<(ju4, *mut JavaThread)>> = match ids {
            None => threads.iter().copied().map(Some).collect(),
            Some(ids) => {
                let by_id: HashMap<i64, _> = threads.iter().filter_map(|&t| Some((self.thread_id(t.0)?, t))).collect();
                ids.iter().map(|id| by_id.get(id).copied()).collect()
            }
        };
        let mut snapshots = vec![];
        for selected in selected {
            let selected = selected.filter(|t| !self.is_virtual_thread(t.0));
            if selected.is_none() && ids.is_none() { continue; }
            snapshots.push(selected.map(|(object, thread)| self.take_snapshot(object, thread, &locks, &synchronizers, options)));
        }
        snapshots
    }

    /// The tid of a java.lang.Thread
    pub(crate) fn thread_id(&self, thread: ju4) -> Option<i64> {
        Some(vm!(self, heap).get_obj_view(thread).ok()?.get(&types::THREAD_TID).ok()?.as_long())
    }

    fn object_field(&self, object: ju4, field: &WellKnownField) -> ju4 {
        if object == 0 { return 0; }
        vm!(self, heap).get_obj_view(object).and_then(|o| o.get(field)).map_or(0, |v| v.as_ref())
    }

    fn thread_status_of(&self, thread: ju4) -> i32 {
        vm!(self, heap).get_obj_view(self.object_field(thread, &types::THREAD_HOLDER)).and_then(|h| h.get_field("threadStatus")).map_or(status::NEW, |s| s.as_int())
    }

    /// current_park_blocker
    fn park_blocker(&self, thread: ju4) -> ju4 { self.object_field(thread, &types::THREAD_PARK_BLOCKER) }

    fn synchronizer_owner(&mut self, object: ju4) -> Option<ju4> {
        self.is_instance_of(object, SYNCHRONIZER).unwrap_or(false).then(|| self.object_field(object, &types::SYNCHRONIZER_OWNER))
    }

    /// Of all inflated monitors
    fn monitor_owners(&self, threads: &Threads) -> HashMap<ju4, ju4> {
        // SAFETY: the threads are stopped, and were not removed from the list.
        let by_id: HashMap<_, _> = threads.iter().filter_map(|&(object, thread)| Some((unsafe { &*thread }.statistics.os_thread?.id, object))).collect();
        self.vm.monitor_table.owners().into_iter().filter_map(|(object, owner)| Some((object, *by_id.get(&owner)?))).collect()
    }

    /// ConcurrentLocksDump: the synchronizers and the threads that own them.
    fn owned_synchronizers(&mut self, threads: &Threads) -> Vec<(ju4, ju4)> {
        for &(_, thread) in threads {
            // SAFETY: they are stopped.
            unsafe { (*thread).retire_tlab_tail(); }
        }
        self.retire_tlab_tail();
        let mut candidates = vec![];
        let mut is_synchronizer: HashMap<usize, bool> = HashMap::new();
        let Some(base) = vm!(self, class_loader).find_loaded_class(SYNCHRONIZER) else { return vec![] };
        let Some(depth) = base.super_depth_if_built() else { return vec![] };
        vm!(self, heap).field_arena_box().object_iterate(|object| {
            // SAFETY: an object of the heap.
            let Some(class) = (unsafe { &*(object as *const Oop) }).klass.get() else { return };
            if class.is_array_klass { return; }
            let class_address = std::ptr::from_ref(class) as usize;
            if *is_synchronizer.entry(class_address).or_insert_with(|| class.is_subtype_of(base, depth)) { candidates.push(object as ju4); }
        });
        candidates.into_iter().map(|object| (object, self.object_field(object, &types::SYNCHRONIZER_OWNER))).filter(|&(_, owner)| owner != 0).collect()
    }

    /// ThreadSnapshot::initialize and dump_stack_at_safepoint
    fn take_snapshot(&mut self, object: ju4, thread: *mut JavaThread, locks: &Locks, synchronizers: &[(ju4, ju4)], options: DumpOptions) -> ThreadSnapshot {
        let is_self = std::ptr::eq(thread, self);
        // SAFETY: the thread is stopped; it is only read, but for its own caches.
        let of = unsafe { &mut *thread };
        let statistics = &of.statistics;
        let contended = if statistics.waiting_monitor != 0 { statistics.waiting_monitor } else { statistics.pending_monitor };
        let is_in_native = !is_self && of.is_in_native_method();
        let (enters, waits, sleeps) = (statistics.enters, statistics.waits, statistics.sleeps);

        let mut state = self.thread_status_of(object);
        let (mut blocker, mut owner) = (0, 0);
        match state {
            status::BLOCKED_ON_MONITOR_ENTER | status::IN_OBJECT_WAIT | status::IN_OBJECT_WAIT_TIMED => {
                let lock_owner = locks.owner_of(contended);
                // It hasn't got the monitor yet, or is about to.
                if contended == 0 || lock_owner == 0 && state == status::BLOCKED_ON_MONITOR_ENTER {
                    state = status::RUNNABLE;
                } else {
                    (blocker, owner) = (contended, lock_owner);
                }
            }
            status::PARKED | status::PARKED_TIMED => {
                blocker = self.park_blocker(object);
                if blocker != 0 { owner = self.synchronizer_owner(blocker).unwrap_or(0); }
            }
            _ => {}
        }

        let mut frames = vec![];
        let mut monitors = vec![];
        if options.max_depth != Some(0) {
            for (frame, locked) in of.frames_with_monitors(options.monitors).into_iter().take(options.max_depth.unwrap_or(usize::MAX)) {
                monitors.extend(locked.into_iter().map(|monitor| (monitor, frames.len() as i32)));
                frames.push(frame);
            }
        }
        if options.monitors {
            // InflatedMonitorsClosure
            let others: Vec<_> = locks.owners.iter().filter(|&(monitor, &by)| by == object && *monitor != contended && !monitors.iter().any(|(m, _)| m == monitor))
                .map(|(&monitor, _)| (monitor, -1)).collect();
            monitors.extend(others);
        }
        ThreadSnapshot {
            thread: self.gc_root(object),
            status: state | if is_in_native { IN_NATIVE } else { 0 },
            blocker: self.gc_root(blocker),
            blocker_owner: self.gc_root(owner),
            enters,
            waits: Waits { count: waits.count + sleeps.count, time: waits.time + sleeps.time },
            frames,
            monitors: monitors.into_iter().map(|(monitor, depth)| (self.gc_root(monitor), depth)).collect(),
            synchronizers: synchronizers.iter().filter(|&&(_, by)| by == object).map(|&(lock, _)| self.gc_root(lock)).collect(),
        }
    }

    fn is_in_native_method(&self) -> bool {
        self.sync.get_state() == super::sync::thread_state::IN_NATIVE && self.vframes().next().is_some_and(|frame| frame.is_native())
    }

    /// The frames, the youngest first, with the objects that each has locked (javaVFrame::locked_monitors).
    fn frames_with_monitors(&mut self, with_monitors: bool) -> Vec<((*const MethodInfo, usize), Vec<ju4>)> {
        let positions = self.java_stack(true);
        if !with_monitors { return positions.into_iter().map(|p| (p, vec![])).collect(); }
        let contended = [self.statistics.pending_monitor, self.statistics.waiting_monitor];
        let mut found_first = false;
        let mut result = Vec::with_capacity(positions.len());
        // SAFETY: nothing here changes the frames.
        let mut vframes = unsafe { &*(self as *const Self) }.vframes();
        for position in positions {
            // `java_stack` leaves out frames without a method.
            let Some(vframe) = vframes.by_ref().find(|vframe| self.method_and_bci(vframe).0 == position.0) else { break };
            // SAFETY: methods stay as long as the VM.
            let mut monitors = self.monitors_of(&vframe, unsafe { &*position.0 }, position.1);
            monitors.reverse();
            // Not the one that the thread waits for.
            monitors.retain(|&monitor| {
                if monitor == 0 || !found_first && contended.contains(&monitor) { return false; }
                found_first = true;
                true
            });
            result.push((position, monitors));
        }
        result
    }

    /// What a frame has locked, the oldest first. The synchronized blocks of javac keep their object in a local.
    pub(crate) fn monitors_of(&self, vframe: &VFrame, method: &MethodInfo, bci: usize) -> Vec<ju4> {
        // SAFETY: as above, for the class of a method.
        let in_blocks = || monitors_at(unsafe { &*method.holder() }, method, bci).unwrap_or_default();
        const MONITOR_ENTER: u8 = 0xc2;
        let has_blocks = method.get_code().is_some_and(|code| code.get_code_vec().contains(&MONITOR_ENTER));
        match vframe {
            VFrame::Interpreted(frame) => {
                let mut monitors = vec![frame.sync_obj_ref];
                if has_blocks {
                    monitors.extend(in_blocks().iter().filter_map(|locals| locals.first()).map(|&local| frame.get_local_val(self.arena.buf(), local).as_ref()));
                }
                monitors
            }
            #[cfg(jit)]
            VFrame::Compiled { frame, depth, .. } => {
                let mut monitors = vec![frame.synchronized_object(*depth)];
                if has_blocks { monitors.extend(in_blocks().iter().map(|locals| frame.first_reference_of(*depth, locals))); }
                monitors
            }
            VFrame::Native { lock, .. } => vec![*lock],
        }
    }

    /// Management::create_thread_info_instance
    fn new_thread_info(&mut self, snapshot: &ThreadSnapshot, options: DumpOptions, has_locks: bool) -> Result<ju4> {
        let _scope = self.scratch_scope();
        let info = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), THREAD_INFO)?;
        let info = self.gc_root(info);
        let trace = self.new_stack_trace(&snapshot.frames)?;
        let object_array = |jt: &JavaThread, roots: &mut dyn Iterator<Item = &GcRoot>| {
            let objects: Vec<_> = roots.map(|root| Slot::obj_ref(root.get())).collect();
            let count = objects.len();
            vm!(jt, heap).alloc_array("java/lang/Object", objects, count).map(Slot::obj_ref)
        };
        let millis = |time: Duration| Slot::long(if MONITORS_CONTENTION.load(Ordering::Relaxed) { time.as_millis() as i64 } else { -1 });
        let object = |root: &GcRoot| Slot::obj_ref(root.get());
        let mut args = vec![
            object(&info), object(&snapshot.thread), Slot::int(snapshot.status), object(&snapshot.blocker), object(&snapshot.blocker_owner),
            Slot::long(snapshot.enters.count as i64), millis(snapshot.enters.time),
            Slot::long(snapshot.waits.count as i64), millis(snapshot.waits.time), Slot::obj_ref(trace),
        ];
        let mut descriptor = "(Ljava/lang/Thread;ILjava/lang/Object;Ljava/lang/Thread;JJJJ[Ljava/lang/StackTraceElement;".to_owned();
        if has_locks {
            descriptor += "[Ljava/lang/Object;[I[Ljava/lang/Object;";
            if options.monitors {
                args.push(object_array(self, &mut snapshot.monitors.iter().map(|(monitor, _)| monitor))?);
                let depths: Vec<_> = snapshot.monitors.iter().map(|&(_, depth)| Slot::int(depth)).collect();
                let count = depths.len();
                args.push(Slot::obj_ref(vm!(self, heap).alloc_array("int", depths, count)?));
            } else {
                args.extend([Slot::NULL; 2]);
            }
            args.push(if options.synchronizers { object_array(self, &mut snapshot.synchronizers.iter())? } else { Slot::NULL });
        }
        self.call_and_resolve_method(THREAD_INFO, "<init>", &(descriptor + ")V"), &args)?;
        Ok(info.get())
    }

    /// ThreadService::find_deadlocks_at_safepoint: the threads that wait for each other. 0: none
    pub(crate) fn find_deadlocks(&mut self, with_synchronizers: bool) -> Result<ju4> {
        self.init_class("java/lang/BaseVirtualThread")?;
        if with_synchronizers { self.init_class(SYNCHRONIZER)?; }
        let deadlocked = self.with_stopped_threads(|jt, threads| {
            let locks = Locks { threads, owners: jt.monitor_owners(threads) };
            // Whom each thread waits for
            let waits_for: Vec<Option<usize>> = threads.iter().map(|&(object, thread)| {
                if jt.is_virtual_thread(object) { return None; }
                // SAFETY: the thread is stopped.
                let pending = unsafe { &*thread }.statistics.pending_monitor;
                let owner = if pending != 0 { locks.owner_of(pending) } else {
                    let blocker = if with_synchronizers { jt.park_blocker(object) } else { 0 };
                    if blocker == 0 { 0 } else { jt.synchronizer_owner(blocker).unwrap_or(0) }
                };
                threads.iter().position(|&(o, _)| owner != 0 && o == owner)
            }).collect();
            cycles(&waits_for).into_iter().map(|i| threads[i].0).collect::<Vec<_>>()
        });
        if deadlocked.is_empty() { return Ok(0); }
        // Allocation doesn't collect, so the objects stay where they are.
        let count = deadlocked.len();
        vm!(self, heap).alloc_array("java/lang/Thread", deadlocked.into_iter().map(Slot::obj_ref).collect(), count)
    }

    /// ThreadsListEnumerator, without the threads of virtual ones
    pub(crate) fn live_platform_threads(&mut self) -> Result<ju4> {
        self.init_class("java/lang/BaseVirtualThread")?;
        let threads: Vec<_> = vm_direct!(self, thread_registry).with_threads(|threads| threads.iter().map(|t| t.0).collect());
        let threads: Vec<_> = threads.into_iter().filter(|&t| !self.is_virtual_thread(t)).map(Slot::obj_ref).collect();
        let count = threads.len();
        vm!(self, heap).alloc_array("java/lang/Thread", threads, count)
    }

    /// find_JavaThread_from_java_tid: calls `f` with the live thread. It runs, so only what may be read at the
    /// same time is safe.
    pub(crate) fn with_thread_of_id<T>(&mut self, id: i64, f: impl FnOnce(&mut JavaThread) -> T) -> Option<T> {
        let is_loaded = self.init_class("java/lang/BaseVirtualThread").is_ok();
        let vm = self.vm.clone();
        vm.thread_registry.with_threads(|threads| {
            let &(object, thread) = threads.iter().find(|t| self.thread_id(t.0) == Some(id))?;
            if is_loaded && self.is_virtual_thread(object) { return None; }
            // SAFETY: it can't end while the list is locked.
            Some(f(unsafe { &mut *thread }))
        })
    }

    /// The threads that the ids of a long[] name (validate_thread_id_array)
    pub(crate) fn thread_ids(&mut self, array: ju4) -> Result<Vec<i64>> {
        let array = vm!(self, heap).get_array_view(array)?;
        let ids = (0..array.len()).map(|i| Ok(array.get(i)?.as_long())).collect::<Result<Vec<_>>>()?;
        if ids.iter().any(|&id| id <= 0) {
            return Err(self.throw_exception_msg("java/lang/IllegalArgumentException", "Invalid thread ID entry").into());
        }
        Ok(ids)
    }
}

impl Locks<'_> {
    /// ObjectSynchronizer::get_lock_owner: its java.lang.Thread, or 0
    fn owner_of(&self, object: ju4) -> ju4 {
        if object == 0 { return 0; }
        if Oop::mark_word(object).load(Ordering::Acquire) & Oop::LOCK_MASK == Oop::UNLOCKED { return 0; }
        if let Some(&owner) = self.owners.get(&object) { return owner; }
        // By a fast lock, perhaps of a monitor that doesn't know its owner yet
        // SAFETY: the threads are stopped.
        self.threads.iter().find(|&&(_, thread)| unsafe { &*thread }.lock_stack.contains(object)).map_or(0, |t| t.0)
    }
}

/// The members of all cycles, where `next` has at most one successor of each.
fn cycles(next: &[Option<usize>]) -> Vec<usize> {
    let mut visited_from = vec![None; next.len()];
    let mut members = vec![];
    for start in 0..next.len() {
        let mut path = vec![];
        let mut at = Some(start);
        while let Some(i) = at.filter(|&i| visited_from[i].is_none()) {
            visited_from[i] = Some(start);
            path.push(i);
            at = next[i];
        }
        if let Some(first) = at.filter(|&i| visited_from[i] == Some(start)).and_then(|i| path.iter().position(|&p| p == i)) {
            members.extend_from_slice(&path[first..]);
        }
    }
    members
}

#[cfg(test)]
mod tests {
    use super::cycles;

    #[test]
    fn test_cycles() {
        assert_eq!(cycles(&[Some(1), Some(0), None]), [0, 1]);
        // 0 waits for a member of the cycle, but isn't one.
        assert_eq!(cycles(&[Some(1), Some(2), Some(1), Some(3)]), [1, 2, 3]);
        assert!(cycles(&[Some(1), Some(2), None]).is_empty());
    }
}
