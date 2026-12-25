//! The compile queues and the threads that serve them (HotSpot's CompileBroker).

use super::code::cache::CodeCache;
use super::dependencies::Dependents;
use super::options::Options;
use super::runtime::{adapters::AdapterLibrary, Environment};
use super::{ci::Ci, code::nmethod::{DebugInfo, Nmethod}, policy, Bailout, CompLevel, Compiler, CompilerKind};
use crate::class_loader::methods::MethodInfo;
use parking_lot::{Condvar, Mutex};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

pub(super) struct CompileTask {
    method: *const MethodInfo,
    pub(super) level: CompLevel,
    osr_bci: Option<usize>,
    pub(super) reason: CompileReason,
}

/// CompileTask::CompileReason
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum CompileReason {
    /// The policy finds that the method is hot: until it isn't any more
    /// (CompileTask::can_become_stale).
    Tiered,
    /// Somebody asks for it.
    #[cfg_attr(not(test), allow(dead_code))]
    Whitebox,
}

impl CompileTask {
    // SAFETY: as below.
    pub(super) fn method(&self) -> &MethodInfo { unsafe { &*self.method } }
}

// SAFETY: methods are Box-pinned until the VM goes, which joins the compiler
// threads first (CompileBroker::drop).
unsafe impl Send for CompileTask {}

/// How long CompileQueue::get waits for a task.
const IDLE_TIME: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Queue {
    tasks: VecDeque<CompileTask>,
    threads: Vec<JoinHandle<()>>,
    shutdown: bool,
}

/// A compiler with what waits for it.
struct Station {
    compiler: Box<dyn Compiler>,
    kind: CompilerKind,
    queue: Mutex<Queue>,
    /// Of the queue, to read without its lock.
    queue_size: AtomicUsize,
    /// There is a task, or the VM is going.
    work: Condvar,
    /// A task is done.
    done: Condvar,
}

struct Shared {
    /// By CompilerKind.
    stations: [Station; 2],
    /// Boxed: signal handlers find it.
    cache: Box<CodeCache>,
    adapters: AdapterLibrary,
    env: Environment,
    dependents: Dependents,
}

pub(crate) struct CompileBroker(Arc<Shared>);

impl CompileBroker {
    /// `fast_allocation`: as in Environment.
    pub(crate) fn new([c1, c2]: [Box<dyn Compiler>; 2], vm: Ci, fast_allocation: bool) -> std::io::Result<Self> {
        policy::initialize();
        let cache = Box::new(CodeCache::reserve()?);
        #[cfg(target_arch = "x86_64")]
        super::code::signals::add(&cache)?;
        let env = Environment::new(&cache, vm, fast_allocation).map_err(std::io::Error::other)?;
        let station = |compiler, kind| Station { compiler, kind, queue: Mutex::default(), queue_size: AtomicUsize::default(), work: Condvar::new(), done: Condvar::new() };
        let shared = Arc::new(Shared {
            stations: [station(c1, CompilerKind::C1), station(c2, CompilerKind::C2)],
            cache,
            env,
            dependents: Dependents::default(),
            adapters: AdapterLibrary::default(),
        });
        for station in &shared.stations { Shared::add_thread(&shared, station.kind, &mut station.queue.lock())?; }
        Ok(CompileBroker(shared))
    }

    pub(crate) fn find_nmethod(&self, pc: usize) -> Option<&Nmethod> { self.0.cache.find(pc) }
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn code_cache(&self) -> &CodeCache { &self.0.cache }
    pub(crate) fn dependents(&self) -> &Dependents { &self.0.dependents }
    pub(crate) fn adapters(&self) -> &AdapterLibrary { &self.0.adapters }
    /// The references in code, and those that compilers have.
    #[cfg(test)]
    pub(crate) fn vm(&self) -> &Ci { &self.0.env.vm }
    /// Keeps an object, wherever the collector moves it.
    pub(crate) fn keep(&self, object: crate::utils::ju4) -> super::ci::objects::ObjectConstant { self.0.env.vm.objects.add(object) }
    pub(crate) fn oops_do(&self, roots: &mut Vec<*mut crate::utils::ju4>) { self.0.env.vm.objects.oops_do(roots) }
    /// Of the methods that wait for the compiler of this level.
    pub(crate) fn queue_size(&self, level: CompLevel) -> usize { self.0.station(level.compiler()).queue_size.load(Ordering::Relaxed) }

    /// Compile `method` in the background, unless that is under way. With -Xbatch
    /// wait for it.
    pub(crate) fn compile_method(&self, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>, reason: CompileReason) {
        // Another request for this method, which comes right behind this one, may not find it queued.
        if compilation_is_complete(method, level, osr_bci) { return; }
        let queued = &method.compilation.queued;
        let station = self.0.station(level.compiler());
        let mut queue = station.queue.lock();
        if !queued.swap(true, Ordering::AcqRel) {
            queue.tasks.push_back(CompileTask { method, level, osr_bci, reason });
            station.queue_size.store(queue.tasks.len(), Ordering::Relaxed);
            station.work.notify_one();
        }
        if Options::get().batch {
            // The other compiler may have it: that one tells nobody here.
            while queued.load(Ordering::Acquire) { station.done.wait_for(&mut queue, Duration::from_millis(1)); }
        }
    }
}

/// CompileBroker::total_compilation_ticks
static COMPILATION_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn total_compilation_time() -> Duration { Duration::from_nanos(COMPILATION_NANOS.load(Ordering::Relaxed)) }

/// CompileBroker::compilation_is_complete: there is the code, or there will never be.
fn compilation_is_complete(method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>) -> bool {
    let state = &method.compilation;
    state.is_not_compilable(level, osr_bci.is_some()) || match osr_bci {
        None => state.comp_level() == level,
        Some(bci) => state.osr_nmethod(bci).is_some_and(|osr| osr.level >= level),
    }
}

impl Drop for CompileBroker {
    fn drop(&mut self) {
        for station in &self.0.stations {
            let threads = {
                let mut queue = station.queue.lock();
                queue.shutdown = true;
                std::mem::take(&mut queue.threads)
            };
            station.work.notify_all();
            for t in threads { let _ = t.join(); }
        }
    }
}

impl Shared {
    fn station(&self, compiler: CompilerKind) -> &Station { &self.stations[compiler as usize] }

    fn add_thread(this: &Arc<Self>, compiler: CompilerKind, queue: &mut Queue) -> std::io::Result<()> {
        let shared = this.clone();
        let index = queue.threads.len();
        let name = format!("{compiler:?} CompilerThread{index}");
        queue.threads.push(std::thread::Builder::new().name(name).spawn(move || {
            // Nobody would compile what waits, and with -Xbatch nobody would go on.
            // The message has been printed.
            if catch_unwind(AssertUnwindSafe(|| shared.compiler_thread_loop(compiler, index))).is_err() { std::process::abort(); }
        })?);
        Ok(())
    }

    /// CompileBroker::possibly_add_compiler_threads. Threads of one compiler start those of the
    /// other, too: that may be busy with something long.
    fn add_threads(this: &Arc<Self>) {
        for station in &this.stations {
            let mut queue = station.queue.lock();
            if queue.shutdown { return; }
            let count = policy::compiler_count(station.kind).min(policy::threads_for(station.kind, queue.tasks.len()));
            // Without another thread the queue only takes longer.
            while queue.threads.len() < count && Self::add_thread(this, station.kind, &mut queue).is_ok() {}
        }
    }

    fn compiler_thread_loop(self: Arc<Self>, compiler: CompilerKind, index: usize) {
        let station = self.station(compiler);
        loop {
            let task = {
                let mut queue = station.queue.lock();
                loop {
                    if queue.shutdown { return; }
                    let task = policy::select_task(&mut queue.tasks);
                    station.queue_size.store(queue.tasks.len(), Ordering::Relaxed);
                    if let Some(task) = task { break task; }
                    // CompileBroker::can_remove: the last one goes if there was nothing to do.
                    let is_idle = station.work.wait_for(&mut queue, IDLE_TIME).timed_out() && queue.tasks.is_empty();
                    if is_idle && !queue.shutdown && index > 0 && index + 1 == queue.threads.len() { queue.threads.pop(); return; }
                }
            };
            self.invoke_compiler_on_method(station, task);
            Self::add_threads(&self);
        }
    }

    fn invoke_compiler_on_method(&self, station: &Station, task: CompileTask) {
        // SAFETY: see CompileTask.
        let method = unsafe { &*task.method };
        let state = &method.compilation;
        let CompileTask { level, osr_bci, .. } = task;
        // Asked for again just before the last compilation was done.
        if compilation_is_complete(method, level, osr_bci) { return Self::finish(station, method); }
        let start = std::time::Instant::now();
        let installed = self.compile_and_install(&*station.compiler, method, level, osr_bci);
        COMPILATION_NANOS.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        let failure = installed.err();
        if Options::get().print {
            // SAFETY: the holder outlives its method.
            let class = unsafe { method.holder().as_ref() }.map_or("?", |c| c.get_name());
            let size = method.get_code().map_or(0, |c| c.get_code_vec().len());
            let result = failure.map_or(String::new(), |reason| format!("   COMPILE SKIPPED: {reason}"));
            let (mark, loop_at) = osr_bci.map_or((' ', String::new()), |bci| ('%', format!(" @ {bci}")));
            eprintln!("    {} {mark} {}::{}{loop_at} ({} bytes){}", level as u8, class.replace('/', "."), method.get_name(), size, result);
        }
        if let Some(reason) = failure {
            state.set_not_compilable(level, osr_bci.is_some());
            if crate::runtime::arguments::flags().AbortVMOnCompilationFailure {
                eprintln!("Not compilable at tier {}: {reason}", level as u8);
                std::process::abort();
            }
        }
        Self::finish(station, method);
    }

    /// ciEnv::register_method
    fn compile_and_install(&self, compiler: &dyn Compiler, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>) -> Result<(), Bailout> {
        loop {
            let mut code = compiler.compile(method, level, osr_bci, &self.env)?;
            if !code.debug_info.iter().all(DebugInfo::can_be_unpacked) { return Err("too many interpreted frames"); }
            let dependencies = std::mem::take(&mut code.dependencies);
            // A class loaded or a call site changed meanwhile: the next code will know it.
            let Some(mut registration) = self.dependents.validate(&dependencies, &self.env.vm) else { continue };
            let nmethod = self.cache.install(method, level, osr_bci, code, &self.adapters)?;
            registration.add(dependencies, nmethod);
            let state = &method.compilation;
            // SAFETY: just installed, for as long as the code cache.
            unsafe { if osr_bci.is_some() { state.add_osr_nmethod(nmethod) } else { state.set_code(&*nmethod) } }
            return Ok(());
        }
    }

    fn finish(station: &Station, method: &MethodInfo) {
        let _queue = station.queue.lock();
        method.compilation.queued.store(false, Ordering::Release);
        station.done.notify_all();
    }
}
