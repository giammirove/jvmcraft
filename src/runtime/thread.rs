//! The life of a Java thread (runtime/javaThread.cpp): how it is made, attached if Java didn't
//! start it, and how it ends.

use std::io::Write;
use std::sync::Arc;

use color_eyre::eyre::{OptionExt, Result};

use super::arena::FrameArena;
use super::jni_handles::{resolve, JObject};
use super::jvm::{vm, vm_direct, vm_mut, JavaThread, RegisteredThread};
use super::oopstorage::StorageId;
use super::sync::{ThreadSync, VmState};
use super::thread_statistics::OsThread;
use super::types::Slot;
use crate::native::native_dispatcher::java_thread_status;
use crate::utils::ju4;

/// JavaThread::ExitType
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitType { Normal, JniDetach }

impl JavaThread {
    /// A thread of `vm` that runs nothing yet. `stack_size`: what Thread's constructor got, or 0.
    pub(crate) fn new(vm: &Arc<VmState>, stack_size: usize) -> JavaThread {
        let stack_size = super::native_stack::java_size(stack_size);
        JavaThread {
            frames: super::frame::FrameStack::for_stack(stack_size),
            arena: FrameArena::for_stack(stack_size),
            native_stack: Default::default(),
            pending_exception: None,
            counter: 0,
            vm_id: super::sync::next_vm_thread_id(),
            thread_obj: Slot::NONE,
            scoped_value_cache: Slot::NONE,
            async_exception: Slot::NONE,
            native_frame: std::ptr::null(),
            stack_walk: std::ptr::null_mut(),
            #[cfg(jit)]
            compiled: crate::compiler::runtime::frames::CompiledState::new(&vm.world),
            vm: vm.clone(),
            vm_ptr: vm.shared_ptr(),
            sync: Arc::new(ThreadSync::new()),
            is_at_poll: false,
            tlab: super::arena::Tlab::empty(),
            scratch_roots: Vec::new(),
            loading_supers: Vec::new(),
            jni_handles: Default::default(),
            lock_stack: super::sync::LockStack::new(),
            statistics: Default::default(),
            heap_access: std::cell::Cell::new(None),
        }
    }

    /// JavaThread::exit. The thread is in Java, and has no frames. Afterwards it isn't one of
    /// the VM's threads any more, and must not touch an object.
    pub(crate) fn exit(&mut self, exit_type: ExitType) {
        let uncaught = self.pending_exception.take();
        if self.thread_obj.as_ref() != 0 && !self.sync.is_shutdown() {
            if let Some(exception) = uncaught {
                self.dispatch_uncaught_exception(exception);
            }
            // It cleans up what the class library knows about the thread.
            self.call_at_exit("exit", "()V", &[self.thread_obj]);
        }
        // The rest of the buffer must be filled while no collection can run: afterwards one
        // could do it at the same time.
        self.retire_tlab_tail();
        super::thread_statistics::EXITED_ALLOCATED_BYTES.fetch_add(self.statistics.allocated_bytes, std::sync::atomic::Ordering::Relaxed);
        vm_direct!(self, thread_registry).thread_exiting(self.vm_id);
        // ensure_join. The object is only safe to touch in Java, but a wait for its monitor is
        // not.
        let monitor = (self.thread_obj.as_ref() != 0).then(|| {
            self.set_thread_status(java_thread_status::TERMINATED);
            let _ = self.set_eetop(0);
            self.inflate(self.thread_obj.as_ref())
        });
        if exit_type == ExitType::JniDetach { self.vm.monitor_table.release_owned_by_current(); }
        if let Some(monitor) = monitor {
            self.blocking_native(true, || monitor.enter());
            self.notify_waiters(&monitor, true);
            let _ = monitor.exit();
        }
        self.transition_to_native(true);
        // Threads::remove, before the memory of the thread is freed.
        vm_direct!(self, thread_registry).unregister(&self.vm.world.lock_threads(), self.vm_id);
    }

    /// To the thread's UncaughtExceptionHandler, which prints it if the program has no other.
    pub(crate) fn dispatch_uncaught_exception(&mut self, exception: ju4) {
        let thread = self.thread_obj;
        if let Some(thrown) = self.call_at_exit("dispatchUncaughtException", "(Ljava/lang/Throwable;)V", &[thread, Slot::obj_ref(exception)]) {
            self.report_exception_of_handler(thrown);
        }
    }

    /// Calls a method of java.lang.Thread. Returns what it throws.
    fn call_at_exit(&mut self, name: &str, descriptor: &str, args: &[Slot]) -> Option<ju4> {
        if let Err(e) = self.call_and_resolve_method("java/lang/Thread", name, descriptor, args) {
            return Some(self.report_to_exception(&e).0);
        }
        self.pending_exception.take()
    }

    fn report_exception_of_handler(&self, exception: ju4) {
        let heap = vm!(self, heap);
        let class = heap.get_obj_view(exception).map_or(String::new(), |e| e.get_classname().replace('/', "."));
        let name = heap.get_obj_view(self.thread_obj.as_ref()).and_then(|t| t.get(&crate::runtime::types::THREAD_NAME)).and_then(|n| heap.get_string(n.as_ref())).unwrap_or_default();
        let _ = writeln!(std::io::stderr(), "\nException: {class} thrown from the UncaughtExceptionHandler in thread \"{name}\"");
    }

    /// java_lang_Thread::set_thread. Thread.isAlive only looks whether it is 0.
    pub(crate) fn set_eetop(&self, value: i64) -> Result<()> {
        vm!(self, heap).get_obj_view(self.thread_obj.as_ref())?.put(&crate::runtime::types::THREAD_EETOP, Slot::long(value))
    }

    /// Universe::main_thread_group
    pub(crate) fn set_main_thread_group(&self, group: ju4) {
        let slot = vm!(self, heap).oop_storage().storage(StorageId::VmGlobal).allocate(group);
        assert!(vm!(self, main_thread_group).set(slot).is_ok(), "the VM has one main thread group");
    }

    fn main_thread_group(&self) -> Result<ju4> {
        Ok(vm!(self, heap).vm_global(*vm!(self, main_thread_group).get().ok_or_eyre("the VM has no threads yet")?))
    }

    /// JavaThread::allocate_threadObj
    fn allocate_thread_obj(&mut self, name: Option<&str>, group: ju4, is_daemon: bool) -> Result<()> {
        let thread = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/Thread")?;
        // The constructor calls Thread.currentThread().
        self.thread_obj = Slot::obj_ref(thread);
        vm_direct!(self, thread_registry).set_thread_obj(self.vm_id, thread);
        self.set_eetop(1)?;

        let group = if group == 0 { self.main_thread_group()? } else { group };
        // Without a name the class library numbers it.
        let (descriptor, last) = match name {
            Some(name) => ("(Ljava/lang/ThreadGroup;Ljava/lang/String;)V", Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?)),
            None => ("(Ljava/lang/ThreadGroup;Ljava/lang/Runnable;)V", Slot::NULL),
        };
        self.call_and_resolve_method("java/lang/Thread", "<init>", descriptor, &[self.thread_obj, Slot::obj_ref(group), last])?;
        if let Some(e) = self.take_pending() { return Err(super::errors::PendingException(e).into()); }
        if is_daemon {
            let heap = vm!(self, heap);
            let holder = heap.get_obj_view(self.thread_obj.as_ref())?.get(&crate::runtime::types::THREAD_HOLDER)?.as_ref();
            heap.get_obj_view(holder)?.put_field("daemon", Slot::int(1))?;
        }
        Ok(())
    }
}

impl RegisteredThread {
    /// A thread for the java.lang.Thread `thread_obj`, on the list of threads. It has to change
    /// to Java before it does anything there: until then a collection doesn't wait for it, but
    /// sees what it has.
    pub(crate) fn register(vm: &Arc<VmState>, thread_obj: ju4, stack_size: usize, is_daemon: bool) -> RegisteredThread {
        let mut thread = RegisteredThread::new(JavaThread::new(vm, stack_size));
        thread.thread_obj = Slot::obj_ref(thread_obj);
        thread.sync.set_state(super::sync::thread_state::BLOCKED);
        vm.thread_registry.register(&vm.world.lock_threads(), thread.vm_id, thread_obj, thread.sync.clone(), is_daemon);
        vm.thread_registry.set_self_ptr(thread.vm_id, thread.addr());
        thread
    }

    /// attach_current_thread: makes the running thread, which Java didn't start, a Java thread
    /// that is in native code. None if there is an exception.
    pub(crate) fn attach_current(vm: &Arc<VmState>, name: Option<&str>, group: JObject, is_daemon: bool) -> Option<RegisteredThread> {
        // SAFETY: a handle of the caller.
        Self::attach(vm, name, |_| Ok(unsafe { resolve(group) }), is_daemon)
    }

    /// JavaThread::create_system_thread_object: a daemon of the VM, in the group above the main one.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn attach_system(vm: &Arc<VmState>, name: &str) -> Option<RegisteredThread> {
        static GROUP_PARENT: crate::runtime::types::WellKnownField = crate::runtime::types::WellKnownField::new("java/lang/ThreadGroup", "parent");
        let system_group = |thread: &JavaThread| Ok(vm!(thread, heap).get_obj_view(thread.main_thread_group()?)?.get(&GROUP_PARENT)?.as_ref());
        let mut thread = Self::attach(vm, Some(name), system_group, true)?;
        const NEAR_MAX_PRIORITY: i32 = 9;
        thread.transition_from_native();
        let heap = vm!(thread, heap);
        let is_set = heap.get_obj_view(thread.thread_obj.as_ref()).and_then(|t| t.get(&crate::runtime::types::THREAD_HOLDER))
            .and_then(|holder| heap.get_obj_view(holder.as_ref())).and_then(|holder| holder.put_field("priority", Slot::int(NEAR_MAX_PRIORITY)));
        thread.transition_to_native(false);
        is_set.is_ok().then_some(thread)
    }

    /// Start a thread of the VM that runs `run`, in native code, and wait until it is on the list of threads.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn start_system(starter: &mut JavaThread, name: &'static str, run: impl FnOnce(&mut JavaThread) + Send + 'static) -> std::io::Result<()> {
        let vm = starter.vm.clone();
        let started = Arc::new(std::sync::Barrier::new(2));
        let is_started = started.clone();
        std::thread::Builder::new().name(name.into()).stack_size(super::native_stack::native_size(0)).spawn(move || {
            let thread = RegisteredThread::attach_system(&vm, name);
            is_started.wait();
            if let Some(mut thread) = thread { run(&mut thread); }
        })?;
        // The new thread can need a collection, which waits for all that are in Java.
        starter.transition_to_native(true);
        started.wait();
        starter.transition_from_native();
        Ok(())
    }

    /// `group`: null for the main one.
    fn attach(vm: &Arc<VmState>, name: Option<&str>, group: impl FnOnce(&JavaThread) -> Result<ju4>, is_daemon: bool) -> Option<RegisteredThread> {
        let mut thread = RegisteredThread::register(vm, 0, 0, is_daemon);
        thread.statistics.os_thread = Some(OsThread::current());
        if !is_daemon { vm.thread_registry.add_attached(); }
        thread.transition_from_native();
        let result = group(&thread).and_then(|group| thread.allocate_thread_obj(name, group, is_daemon));
        if let Err(e) = &result {
            // JavaThread::cleanup_failed_attach_current_thread
            log::warn!("a thread can't be attached: {e}");
            thread.retire_tlab_tail();
        } else {
            thread.set_thread_status(java_thread_status::RUNNABLE);
        }
        thread.transition_to_native(false);
        if result.is_err() && !is_daemon { vm.thread_registry.remove_attached(); }
        result.is_ok().then_some(thread)
    }

    /// jni_DetachCurrentThread, of a thread that `attach_current` made.
    pub(crate) fn detach_current(mut self) {
        self.transition_from_native();
        let heap = vm!(self, heap);
        let is_daemon = heap.get_obj_view(self.thread_obj.as_ref()).and_then(|t| t.get(&crate::runtime::types::THREAD_HOLDER))
            .and_then(|holder| heap.get_obj_view(holder.as_ref())).and_then(|holder| holder.get_field("daemon")).is_ok_and(|d| d.as_int() != 0);
        self.exit(ExitType::JniDetach);
        if !is_daemon { self.vm.thread_registry.remove_attached(); }
    }

    /// Threads::destroy_vm, by a thread that `attach_current` made, for a process about to exit:
    /// waits for the other non-daemon threads, runs the shutdown hooks, then stops the world for
    /// good. Daemon threads are not unwound; those running Java stop at a poll and those in native
    /// code block when they return from it.
    pub(crate) fn destroy_vm(mut self) {
        self.vm.thread_registry.remove_attached();
        // Still in native code, so that a collection doesn't wait for us.
        vm_direct!(self, thread_registry).join_all();
        self.transition_from_native();

        // JavaThread::invoke_shutdown_hooks. An exception from it is dropped.
        if let Err(e) = self.call_and_resolve_method("java/lang/Shutdown", "shutdown", "()V", &[]) {
            log::warn!("[JVM] Shutdown.shutdown: {}", e);
        }
        self.pending_exception = None;

        self.claim_safepoint();
        self.drop_heap_access();
        let world = Arc::clone(&self.vm.world);
        // Never released: this safepoint lasts until the process is gone.
        std::mem::forget(world.stop_the_world());
        // It stays on the list of threads, which nobody may change any more.
        self.into_raw();
    }
}
