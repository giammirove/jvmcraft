//! When to compile a method, and at what level (HotSpot's CompilationPolicy): from the
//! interpreter to level 3, where it is profiled, and then to level 4; to level 2 for a while
//! if C2 has much to do, and to level 1 if there is nothing to learn or C2 can't compile it.

use super::{broker::{CompileBroker, CompileReason, CompileTask}, code::nmethod::Nmethod, options::Options, CompLevel, CompilerKind};
use crate::class_loader::methods::MethodInfo;
use crate::runtime::{safepoint::end_of_last_safepoint_millis, time::elapsed_millis};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

const TIER0_INVOKE_NOTIFY_FREQ_LOG: u32 = 7;
const TIER0_BACKEDGE_NOTIFY_FREQ_LOG: u32 = 10;
/// The policy hears of a call when these bits of its counter are zero.
static INVOKE_MASK: AtomicU32 = AtomicU32::new(notify_mask(TIER0_INVOKE_NOTIFY_FREQ_LOG));
static BACKEDGE_MASK: AtomicU32 = AtomicU32::new(notify_mask(TIER0_BACKEDGE_NOTIFY_FREQ_LOG));

/// Tier2InvokeNotifyFreqLog and its like, for code of these levels.
pub(crate) const fn notify_mask_in_code(level: CompLevel, is_backedge: bool, is_inlined: bool) -> u32 {
    notify_mask(match (level, is_backedge) {
        (_, false) if is_inlined => 20,
        (CompLevel::LimitedProfile, false) => 11,
        (CompLevel::LimitedProfile, true) => 14,
        (_, false) => 10,
        (_, true) => 13,
    })
}

const fn notify_mask(freq_log: u32) -> u32 { ((1 << freq_log) - 1) * InvocationCounter::INCREMENT }
const TIER3_INVOCATION_THRESHOLD: f64 = 200.0;
const TIER3_MIN_INVOCATION_THRESHOLD: f64 = 100.0;
const TIER3_COMPILE_THRESHOLD: f64 = 2000.0;
const TIER3_LOAD_FEEDBACK: f64 = 5.0;
/// Tier3DelayOn and Tier3DelayOff: methods that wait for each thread of C2.
const TIER3_DELAY_ON: usize = 5;
const TIER3_DELAY_OFF: usize = 2;
const TIER4_INVOCATION_THRESHOLD: f64 = 5000.0;
const TIER4_MIN_INVOCATION_THRESHOLD: f64 = 600.0;
const TIER4_COMPILE_THRESHOLD: f64 = 15000.0;
const TIER4_BACKEDGE_THRESHOLD: f64 = 40000.0;
const TIER4_LOAD_FEEDBACK: f64 = 3.0;
/// TieredOldPercentage
const OLD_SCALE: f64 = 10.0;
/// TieredCompileTaskTimeout, in milliseconds as the next two.
const COMPILE_TASK_TIMEOUT: u64 = 50;
const TIERED_RATE_UPDATE_MIN_TIME: u64 = 1;
const TIERED_RATE_UPDATE_MAX_TIME: u64 = 25;
const HUGE_METHOD_LIMIT: usize = 8000;

/// A count above a sticky overflow bit (invocationCounter.hpp). Threads increment
/// it without synchronization, as in HotSpot: lost counts don't matter.
#[derive(Default)]
pub(crate) struct InvocationCounter(AtomicU32);

impl InvocationCounter {
    const CARRY: u32 = 1;
    const INCREMENT: u32 = 2;
    pub(crate) const LIMIT: u32 = 1 << 30;

    /// Whether this is an event to tell the policy about.
    #[inline(always)]
    fn increment(&self, mask: u32) -> bool {
        let n = self.0.load(Ordering::Relaxed).wrapping_add(Self::INCREMENT);
        self.0.store(n, Ordering::Relaxed);
        n & mask == 0
    }
    /// Where compiled code counts, and what it adds.
    pub(crate) fn address(&self) -> usize { self.0.as_ptr() as usize }
    pub(crate) const STEP: i32 = Self::INCREMENT as i32;
    #[inline(always)]
    pub(crate) fn invoked(&self) -> bool { self.increment(INVOKE_MASK.load(Ordering::Relaxed)) }
    #[inline(always)]
    pub(crate) fn branched_back(&self) -> bool { self.increment(BACKEDGE_MASK.load(Ordering::Relaxed)) }

    pub(crate) fn count(&self) -> u32 {
        let n = self.0.load(Ordering::Relaxed);
        if n & Self::CARRY != 0 { Self::LIMIT } else { n / Self::INCREMENT }
    }
    /// Method::invocation_count and backedge_count: with what profiled code has counted.
    fn count_with(&self, profiled: Option<&Self>) -> u32 {
        let profiled = profiled.map_or(0, |c| c.count());
        if self.count() == Self::LIMIT || profiled == Self::LIMIT { Self::LIMIT } else { self.count() + profiled }
    }

    fn set_carry_on_overflow(&self) {
        if self.count() > Self::LIMIT / 2 { self.0.fetch_or(Self::CARRY, Ordering::Relaxed); }
    }
}

/// How fast the counters of a method go up (Method::rate), when last looked at.
#[derive(Default)]
pub(crate) struct EventRate {
    prev_time: AtomicU64,
    prev_event_count: AtomicU32,
    /// Events per millisecond, the bits of an f32.
    rate: AtomicU32,
}

/// The calls and the jumps back, in the interpreter and in code with a full profile.
fn counts(method: &MethodInfo) -> (u32, u32) {
    let (state, data) = (&method.compilation, method.compilation.data());
    (state.invocations.count_with(data.map(|d| &d.invocations)), state.backedges.count_with(data.map(|d| &d.backedges)))
}
fn event_count(method: &MethodInfo) -> u32 { let (i, b) = counts(method); i + b }

/// CompilationPolicy::update_rate, at the time `now`.
fn update_rate(now: u64, method: &MethodInfo) {
    let state = &method.compilation.rate;
    let set_rate = |rate: f32| state.rate.store(rate.to_bits(), Ordering::Relaxed);
    if is_old(method) { return set_rate(0.0); }
    // Nothing ran in a safepoint.
    if now.saturating_sub(end_of_last_safepoint_millis()) < TIERED_RATE_UPDATE_MIN_TIME { return; }
    let time = now.saturating_sub(state.prev_time.load(Ordering::Relaxed));
    let events = event_count(method);
    let new_events = events.saturating_sub(state.prev_event_count.load(Ordering::Relaxed));
    if time >= TIERED_RATE_UPDATE_MIN_TIME && new_events > 0 {
        state.prev_time.store(now, Ordering::Relaxed);
        state.prev_event_count.store(events, Ordering::Relaxed);
        set_rate(new_events as f32 / time as f32);
    } else if time > TIERED_RATE_UPDATE_MAX_TIME && new_events == 0 {
        set_rate(0.0);
    }
}

/// CompilationPolicy::is_stale: nothing has happened for a while.
fn is_stale(now: u64, method: &MethodInfo) -> bool {
    let state = &method.compilation.rate;
    now.saturating_sub(state.prev_time.load(Ordering::Relaxed)) > COMPILE_TASK_TIMEOUT
        && now.saturating_sub(end_of_last_safepoint_millis()) > COMPILE_TASK_TIMEOUT
        && event_count(method) == state.prev_event_count.load(Ordering::Relaxed)
}

/// CompilationPolicy::is_old: so hot that it is compiled in any case.
fn is_old(method: &MethodInfo) -> bool {
    let (i, b) = counts(method);
    Predicate::Call.apply_scaled(CompLevel::None, i, b, OLD_SCALE) || Predicate::Loop.apply_scaled(CompLevel::None, i, b, OLD_SCALE)
}

/// CompilationPolicy::weight, below what was compiled before (compare_methods): that
/// comes back from a deoptimization.
fn priority(method: &MethodInfo) -> (bool, f64) {
    let state = &method.compilation;
    let rate = f32::from_bits(state.rate.rate.load(Ordering::Relaxed)) as f64;
    let (i, b) = counts(method);
    (state.was_compiled(), (rate + 1.0) * (i as f64 + 1.0) * (b as f64 + 1.0))
}

/// CompilationPolicy::select_task: takes the hottest method out of the queue, and drops
/// those that aren't used any more.
pub(super) fn select_task(tasks: &mut VecDeque<CompileTask>) -> Option<CompileTask> {
    let now = elapsed_millis();
    // Threads wait for a blocking task.
    if !Options::get().batch {
        tasks.retain(|task| {
            let method = task.method();
            let keep = task.reason != CompileReason::Tiered || is_old(method) || !is_stale(now, method);
            if !keep { method.compilation.queued.store(false, Ordering::Release); }
            keep
        });
    }
    let mut hottest: Option<(usize, (bool, f64))> = None;
    for (i, task) in tasks.iter().enumerate() {
        update_rate(now, task.method());
        let priority = priority(task.method());
        if hottest.is_none_or(|(_, highest)| priority > highest) { hottest = Some((i, priority)); }
    }
    let mut task = tasks.remove(hottest?.0)?;
    // It was profiled before, and waits for C2 again.
    if task.level == CompLevel::FullProfile && Options::get().stop_at_level > CompLevel::FullProfile && is_method_profiled(task.method()) {
        task.level = CompLevel::LimitedProfile;
    }
    Some(task)
}

/// CompilationPolicy::compile. What C2 can't compile gets code of level 1.
fn compile(broker: &CompileBroker, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>) {
    let state = &method.compilation;
    if level == CompLevel::None || state.queued.load(Ordering::Acquire) { return; }
    if !can_be_compiled(method, level, osr_bci.is_some()) {
        if level != CompLevel::FullOptimization { return; }
        if let Some(osr) = osr_bci.and_then(|bci| state.osr_nmethod(bci)).filter(|osr| osr.level > CompLevel::Simple) { osr.make_not_entrant(); }
        return compile(broker, method, CompLevel::Simple, osr_bci);
    }
    update_rate(elapsed_millis(), method);
    broker.compile_method(method, level, osr_bci, CompileReason::Tiered);
}

/// CompilationPolicy::handle_counter_overflow
fn handle_counter_overflow(method: &MethodInfo) {
    let state = &method.compilation;
    state.invocations.set_carry_on_overflow();
    state.backedges.set_carry_on_overflow();
    if let Some(data) = state.data() {
        data.invocations.set_carry_on_overflow();
        data.backedges.set_carry_on_overflow();
    }
}

/// CompilationPolicy::event for a call of a method that isn't compiled.
#[cold]
pub(crate) fn invocation_event(broker: &CompileBroker, method: &MethodInfo) {
    handle_counter_overflow(method);
    method_invocation_event(broker, method, method.compilation.comp_level());
}

fn method_invocation_event(broker: &CompileBroker, method: &MethodInfo, level: CompLevel) {
    let next = call_event(broker, method, level);
    if next != level { compile(broker, method, next, None); }
}

/// CompilationPolicy::event for a backward branch to `bci` in the interpreter: code to
/// go on with, if there is some.
#[cold]
pub(crate) fn back_branch_event<'a>(broker: &CompileBroker, method: &'a MethodInfo, bci: usize) -> Option<&'a Nmethod> {
    handle_counter_overflow(method);
    method_back_branch_event(broker, method, method, bci, CompLevel::None, None);
    better_osr_nmethod(method, bci, CompLevel::None)
}

/// CompilationPolicy::event in the compiled code `nmethod`, for a call of `method`, which is
/// inlined there or is its own, or for a branch back to `bci` in it: whether there is better
/// code for that loop.
#[cold]
pub(crate) fn compiled_code_event(broker: &CompileBroker, nmethod: &Nmethod, method: &MethodInfo, bci: Option<usize>) -> bool {
    // SAFETY: a method outlives its code.
    let compiled = unsafe { &*nmethod.method };
    handle_counter_overflow(compiled);
    handle_counter_overflow(method);
    let Some(bci) = bci else {
        method_invocation_event(broker, compiled, nmethod.level);
        return false;
    };
    method_back_branch_event(broker, compiled, method, bci, nmethod.level, Some(nmethod));
    better_osr_nmethod(method, bci, nmethod.level).is_some()
}

/// The code for a loop, if it is of a higher level or of the last one there will be.
fn better_osr_nmethod(method: &MethodInfo, bci: usize, level: CompLevel) -> Option<&Nmethod> {
    let expected = match level {
        CompLevel::None => CompLevel::Simple,
        CompLevel::Simple => CompLevel::LimitedProfile,
        CompLevel::LimitedProfile => CompLevel::FullProfile,
        _ => CompLevel::FullOptimization,
    };
    let expected = if method.compilation.is_not_compilable(expected, true) { CompLevel::Simple } else { expected };
    method.compilation.osr_nmethod(bci).filter(|osr| osr.level >= expected && osr.level != level)
}

/// `inlined`: the method with the loop, in `method` or that itself.
fn method_back_branch_event(broker: &CompileBroker, method: &MethodInfo, inlined: &MethodInfo, bci: usize, level: CompLevel, nmethod: Option<&Nmethod>) {
    let next = loop_event(broker, inlined, bci, level);
    let max_osr_level = inlined.compilation.osr_comp_level();
    // At least for this loop.
    if next != level { compile(broker, inlined, next, Some(bci)); }
    // Maybe there were enough calls, too.
    let mut level = method.compilation.comp_level();
    let mut next = call_event(broker, method, level);
    if !std::ptr::eq(method, inlined) {
        let nmethod = nmethod.expect("the code that it is inlined in");
        if max_osr_level == CompLevel::FullOptimization {
            // The loop has better code, which the enclosing method would only get at by
            // deoptimization, each time.
            if nmethod.osr_bci.is_some() {
                nmethod.make_not_entrant();
            } else if next != CompLevel::FullOptimization {
                level = CompLevel::None;
                nmethod.make_not_entrant();
            }
        }
        if next == CompLevel::LimitedProfile && max_osr_level == CompLevel::FullProfile { next = CompLevel::FullProfile; }
    }
    if next != level { compile(broker, method, next, None); }
}

/// CompilationPolicy::should_not_inline: whether C1 leaves a call alone in code of this level, as
/// C2 has compiled a loop of the callee. Code with that inlined would be given up for it each
/// time (see `method_back_branch_event`).
pub(crate) fn should_not_inline(callee: &MethodInfo, level: CompLevel) -> bool {
    matches!(level, CompLevel::FullProfile | CompLevel::LimitedProfile) && callee.compilation.osr_comp_level() == CompLevel::FullOptimization
}

/// CallPredicate and LoopPredicate
#[derive(Copy, Clone, PartialEq)]
enum Predicate { Call, Loop }

impl Predicate {
    /// Whether so many calls and jumps back are enough to leave the level.
    fn apply_scaled(self, level: CompLevel, i: u32, b: u32, scale: f64) -> bool {
        let scale = scale * Options::get().threshold_scaling;
        let (i, b) = (i as f64, b as f64);
        let calls = |calls: f64, least: f64, sum: f64| i >= calls * scale || (i >= least * scale && i + b >= sum * scale);
        match (self, level) {
            (Predicate::Call, CompLevel::None | CompLevel::LimitedProfile) => calls(TIER3_INVOCATION_THRESHOLD, TIER3_MIN_INVOCATION_THRESHOLD, TIER3_COMPILE_THRESHOLD),
            (Predicate::Call, CompLevel::FullProfile) => calls(TIER4_INVOCATION_THRESHOLD, TIER4_MIN_INVOCATION_THRESHOLD, TIER4_COMPILE_THRESHOLD),
            (Predicate::Loop, CompLevel::None | CompLevel::LimitedProfile) => b >= Options::get().backedge_threshold as f64 * scale,
            (Predicate::Loop, CompLevel::FullProfile) => b >= TIER4_BACKEDGE_THRESHOLD.min(Options::get().backedge_threshold as f64) * scale,
            _ => true,
        }
    }
    fn apply(self, broker: &CompileBroker, level: CompLevel, i: u32, b: u32) -> bool {
        let scale = match level {
            CompLevel::None | CompLevel::LimitedProfile => threshold_scale(broker, CompLevel::FullProfile, TIER3_LOAD_FEEDBACK),
            _ => threshold_scale(broker, CompLevel::FullOptimization, TIER4_LOAD_FEEDBACK),
        };
        self.apply_scaled(level, i, b, scale)
    }
}

/// The longer the queue, the hotter a method has to be.
fn threshold_scale(broker: &CompileBroker, level: CompLevel, feedback: f64) -> f64 {
    broker.queue_size(level) as f64 / (feedback * compiler_count(level.compiler()) as f64) + 1.0
}

/// The calls and the jumps back in code with a full profile, since that was last found wrong.
fn profiled_counts(method: &MethodInfo) -> Option<(u32, u32)> { method.compilation.data().map(|d| d.new_counts()) }

fn is_method_profiled(method: &MethodInfo) -> bool {
    profiled_counts(method).is_some_and(|(i, b)| Predicate::Call.apply_scaled(CompLevel::FullProfile, i, b, 1.0))
}

/// CompilationPolicy::is_trivial
fn is_trivial(method: &MethodInfo) -> bool { method.is_accessor() || method.is_constant_getter() }

/// CompilationPolicy::common: the level for a method that is at `level`. `at_once`: although
/// C2 has much to do (disable_feedback).
fn common(broker: &CompileBroker, method: &MethodInfo, level: CompLevel, predicate: Predicate, at_once: bool) -> CompLevel {
    use CompLevel::*;
    let (i, b) = counts(method);
    let c2_queue = broker.queue_size(FullOptimization);
    let next = if !Options::get().tiered {
        // The interpreter doesn't profile, so its counters have to do.
        if level == None && predicate.apply(broker, None, i, b) { FullOptimization } else { level }
    } else if is_trivial(method) {
        Simple
    } else {
        match level {
            None if common(broker, method, FullProfile, predicate, at_once) == FullOptimization => FullOptimization,
            None if predicate.apply(broker, None, i, b) => {
                // Code of level 3 is slower than that of level 2: not while C2 lets it wait.
                if !at_once && c2_queue > TIER3_DELAY_ON * compiler_count(CompilerKind::C2) { LimitedProfile } else { FullProfile }
            }
            // It was profiled before.
            LimitedProfile if is_method_profiled(method) => FullOptimization,
            LimitedProfile if method.compilation.data().is_some_and(|d| !d.would_profile()) => FullOptimization,
            LimitedProfile if at_once || (c2_queue <= TIER3_DELAY_OFF * compiler_count(CompilerKind::C2) && predicate.apply(broker, LimitedProfile, i, b)) => FullProfile,
            FullProfile => match (method.compilation.data(), profiled_counts(method)) {
                (Some(data), Some((i, b))) if !data.would_profile() || predicate.apply(broker, FullProfile, i, b) => FullOptimization,
                _ => level,
            },
            _ => level,
        }
    };
    if next == level { level } else { next.min(Options::get().stop_at_level) }
}

/// CompilationPolicy::loop_event
fn loop_event(broker: &CompileBroker, method: &MethodInfo, bci: usize, level: CompLevel) -> CompLevel {
    let next = common(broker, method, level, Predicate::Loop, true);
    // A method with such code came back to the interpreter only for a while, and the code asks for
    // that of C2. For WebAssembly it may never get to: each exception that the loop catches leaves it.
    // But without code for this loop nothing has counted its calls and branches yet.
    let osr_level = method.compilation.osr_comp_level().min(next);
    let was_profiled = || method.compilation.osr_nmethod(bci).is_some_and(|osr| osr.level == CompLevel::FullProfile);
    let asks_itself = !(cfg!(target_family = "wasm") && next == CompLevel::FullOptimization && was_profiled());
    if level == CompLevel::None && osr_level > CompLevel::None && asks_itself { osr_level } else { next }
}

/// CompilationPolicy::call_event
fn call_event(broker: &CompileBroker, method: &MethodInfo, level: CompLevel) -> CompLevel {
    // initial_compile_level
    if level == CompLevel::None && Options::get().comp {
        let first = if Options::get().tiered { CompLevel::FullProfile } else { CompLevel::FullOptimization };
        return first.min(Options::get().stop_at_level);
    }
    let osr_level = method.compilation.osr_comp_level().min(common(broker, method, level, Predicate::Loop, true));
    let next = common(broker, method, level, Predicate::Call, is_old(method));
    // Not lower than the code for its loops, so that not every call has to enter one first.
    if osr_level == CompLevel::FullOptimization && level == CompLevel::FullProfile {
        return if method.compilation.data().is_some_and(|d| d.invocations.count() >= 1) { CompLevel::FullOptimization } else { next };
    }
    next.max(osr_level)
}

/// CompilationPolicy::can_be_compiled and can_be_osr_compiled. What rules a method out does
/// so for good (CompileBroker::compilation_is_prohibited).
fn can_be_compiled(method: &MethodInfo, level: CompLevel, is_osr: bool) -> bool {
    let state = &method.compilation;
    if state.is_not_compilable(level, false) || (is_osr && state.is_not_compilable(level, true)) { return false; }
    // SAFETY: the holder outlives its method.
    let class = unsafe { method.holder().as_ref() };
    let allowed = !method.is_native()
        && class.is_some_and(|c| !Options::get().excludes(c.get_name(), method.get_name()))
        && method.get_code().is_some_and(|c| c.get_code_vec().len() <= HUGE_METHOD_LIMIT);
    if !allowed { state.set_not_compilable(level, false); }
    allowed
}

/// CompilationPolicy::is_mature: whether the profile of a method can tell what never happens.
/// With -Xcomp it never can.
pub(super) fn is_mature(method: &MethodInfo) -> bool {
    const PROFILE_MATURITY: f64 = 0.2;
    let Some(data) = method.compilation.data().filter(|_| !Options::get().comp) else { return false };
    let (i, b) = (data.invocations.count(), data.backedges.count());
    [Predicate::Call, Predicate::Loop].iter().any(|p| p.apply_scaled(CompLevel::FullProfile, i, b, PROFILE_MATURITY))
}

/// CompilerConfig::scaled_freq_log
fn scaled_freq_log(freq_log: u32) -> u32 {
    let scaled = f64::from(1u32 << freq_log) * Options::get().threshold_scaling;
    // As many bits as the counters have.
    if scaled < 1.0 { 0 } else { (scaled as u64).ilog2().min(31) }
}

/// CompilationPolicy::initialize
pub(crate) fn initialize() {
    if Options::get().comp { INVOKE_MASK.store(0, Ordering::Relaxed); }
    // Ask often enough to notice a lower threshold.
    let freq_log = scaled_freq_log(Options::get().backedge_threshold.max(1).ilog2().min(TIER0_BACKEDGE_NOTIFY_FREQ_LOG));
    if !Options::get().comp { INVOKE_MASK.store(notify_mask(scaled_freq_log(TIER0_INVOKE_NOTIFY_FREQ_LOG)), Ordering::Relaxed); }
    BACKEDGE_MASK.store(notify_mask(freq_log), Ordering::Relaxed);
}

/// How many threads a queue of this length is worth, with the memory that they would take.
pub(crate) fn threads_for(compiler: CompilerKind, queue_size: usize) -> usize {
    let (tasks, memory) = match compiler { CompilerKind::C1 => (4, 100 << 20), CompilerKind::C2 => (2, 200 << 20) };
    match queue_size / tasks {
        0 => 0,
        count => count.min(free_memory() / memory),
    }
}
/// os::free_memory
#[cfg(not(target_family = "wasm"))]
fn free_memory() -> usize {
    // SAFETY: sysinfo fills it.
    let info = unsafe { let mut info: libc::sysinfo = std::mem::zeroed(); libc::sysinfo(&mut info); info };
    info.freeram as usize * info.mem_unit as usize
}
/// There it is what the memory can grow to.
#[cfg(target_family = "wasm")]
fn free_memory() -> usize {
    // SAFETY: no preconditions.
    unsafe { libc::sysconf(libc::_SC_AVPHYS_PAGES) as usize * libc::sysconf(libc::_SC_PAGESIZE) as usize }
}

/// -XX:CICompilerCountPerCPU, a third of them for C1. If there is only one compiler, it has all.
pub(crate) fn compiler_count(compiler: CompilerKind) -> usize {
    static COUNTS: OnceLock<[usize; 2]> = OnceLock::new();
    COUNTS.get_or_init(|| {
        let log = |n: usize| n.max(1).ilog2() as usize;
        let log_cpu = log(std::thread::available_parallelism().map_or(1, |n| n.get()));
        let count = log_cpu * log(log_cpu) * 3 / 2;
        if Options::get().stop_at_level < CompLevel::FullOptimization { return [count.max(1); 2]; }
        let c1 = (count.max(2) / 3).max(1);
        [c1, (count.max(2) - c1).max(1)]
    })[compiler as usize]
}
