//! Compilers and what they share.

pub(crate) mod asm;
pub(crate) mod bit_set;
pub(crate) mod broker;
pub(crate) mod c1;
pub(crate) mod c2;
pub(crate) mod ci;
pub(crate) mod code;
pub(crate) mod dependencies;
pub(crate) mod method_data;
pub(crate) mod options;
pub(crate) mod policy;
pub(crate) mod runtime;
#[cfg(target_family = "wasm")]
pub(crate) mod wasm;
#[cfg(all(test, target_arch = "x86_64"))]
mod tests;

use crate::class_loader::methods::MethodInfo;
use code::nmethod::{CompiledCode, Nmethod};
use method_data::MethodData;
use runtime::{adapters::AdapterEntry, stubs::CompiledEntry};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::OnceLock;

/// HotSpot's CompLevel.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CompLevel {
    /// The interpreter.
    None = 0,
    /// C1 without profiling.
    Simple = 1,
    /// C1 with counters of calls and loops only.
    LimitedProfile = 2,
    /// C1 with a full profile (`method_data`).
    FullProfile = 3,
    /// C2.
    FullOptimization = 4,
}

impl CompLevel {
    pub(crate) fn is_profiling(self) -> bool { matches!(self, CompLevel::LimitedProfile | CompLevel::FullProfile) }
    /// The compiler for code of this level.
    pub(crate) fn compiler(self) -> CompilerKind { if self == CompLevel::FullOptimization { CompilerKind::C2 } else { CompilerKind::C1 } }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompilerKind { C1 = 0, C2 = 1 }

/// Why a method can't be compiled (HotSpot's BAILOUT).
pub(crate) type Bailout = &'static str;

/// A compiler, as the broker sees it (AbstractCompiler).
pub(crate) trait Compiler: Send + Sync {
    /// `osr_bci`: the loop header to enter from the interpreter (OSR), or None for code
    /// that calls enter.
    fn compile(&self, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>, env: &runtime::Environment) -> Result<CompiledCode, Bailout>;
}

/// The compilation state of a method: what HotSpot keeps in its MethodCounters
/// and in Method::_code and its flags.
pub(crate) struct MethodState {
    pub(crate) invocations: policy::InvocationCounter,
    pub(crate) backedges: policy::InvocationCounter,
    pub(crate) rate: policy::EventRate,
    /// Method::_method_data, once there is code that counts.
    data: OnceLock<Box<MethodData>>,
    code: AtomicPtr<Nmethod>,
    from_compiled_entry: CompiledEntry,
    /// Method::_adapter, once needed.
    pub(crate) adapter: AtomicPtr<AdapterEntry>,
    /// Those for on-stack replacement (InstanceKlass::osr_nmethods).
    osr_nmethods: AtomicPtr<Nmethod>,
    /// It has had code (MethodCounters::highest_comp_level).
    was_compiled: AtomicBool,
    /// queued_for_compilation
    pub(crate) queued: AtomicBool,
    /// is_not_c1_compilable and is_not_c2_compilable
    not_compilable: [AtomicBool; 2],
    /// The same for on-stack replacement.
    not_osr_compilable: [AtomicBool; 2],
    /// decompile_count
    decompilations: AtomicU32,
    /// A check failed that was moved to where the bytecodes have none: don't move any
    /// (MethodData::trap_count).
    predicate_failed: AtomicBool,
    /// guaranteed_monitor_matching, once somebody has asked.
    balanced_monitors: OnceLock<bool>,
}

/// Bytes from a method to its `from_compiled_entry`.
pub(crate) const FROM_COMPILED_ENTRY_OFFSET: i32 =
    (std::mem::offset_of!(MethodInfo, compilation) + std::mem::offset_of!(MethodState, from_compiled_entry)) as i32;

impl Default for MethodState {
    fn default() -> Self {
        MethodState {
            invocations: Default::default(),
            backedges: Default::default(),
            rate: Default::default(),
            data: Default::default(),
            code: AtomicPtr::default(),
            from_compiled_entry: CompiledEntry::default(),
            adapter: AtomicPtr::default(),
            osr_nmethods: AtomicPtr::default(),
            was_compiled: AtomicBool::default(),
            queued: AtomicBool::default(),
            not_compilable: Default::default(),
            not_osr_compilable: Default::default(),
            decompilations: AtomicU32::default(),
            predicate_failed: AtomicBool::default(),
            balanced_monitors: OnceLock::new(),
        }
    }
}

/// -XX:PerMethodRecompilationCutoff, which HotSpot has for C2.
const RECOMPILATION_CUTOFF: u32 = 400;

impl MethodState {
    /// ciMethod::ensure_method_data, of the method with this bytecode.
    pub(crate) fn ensure_data(&self, code: &[u8]) -> &MethodData { self.data.get_or_init(|| Box::new(MethodData::new(code))) }
    pub(crate) fn data(&self) -> Option<&MethodData> { self.data.get().map(|d| &**d) }
    pub(crate) fn was_compiled(&self) -> bool { self.was_compiled.load(Ordering::Relaxed) }
    /// That of its `CompiledEntry`.
    #[cfg(target_family = "wasm")]
    pub(crate) fn number(&self) -> Result<u32, Bailout> { self.from_compiled_entry.number() }
    fn predicate_failed(&self) { self.predicate_failed.store(true, Ordering::Relaxed); }
    /// Compilation::is_optimistic
    pub(crate) fn is_optimistic(&self) -> bool { !self.predicate_failed.load(Ordering::Relaxed) }
    pub(crate) fn is_invalidated_too_often(&self) -> bool { self.decompilations.load(Ordering::Relaxed) > RECOMPILATION_CUTOFF }
    /// Method::unlink_code: calls don't enter `code` any more. A method that this happens
    /// to again and again isn't worth it.
    fn code_was_invalidated(&self, code: &Nmethod) {
        if self.decompilations.fetch_add(1, Ordering::Relaxed) == RECOMPILATION_CUTOFF {
            self.set_not_compilable(code.level, false);
            self.set_not_compilable(code.level, true);
        }
        let code = code as *const Nmethod as *mut Nmethod;
        if self.code.load(Ordering::Acquire) != code { return; }
        // In this order: nobody compiles the method again before it is without code.
        self.from_compiled_entry.clear();
        let _ = self.code.compare_exchange(code, std::ptr::null_mut(), Ordering::AcqRel, Ordering::Relaxed);
    }
    fn not_compilable(&self, level: CompLevel, is_osr: bool) -> &AtomicBool {
        &(if is_osr { &self.not_osr_compilable } else { &self.not_compilable })[level.compiler() as usize]
    }
    pub(crate) fn is_not_compilable(&self, level: CompLevel, is_osr: bool) -> bool { self.not_compilable(level, is_osr).load(Ordering::Relaxed) }
    /// Method::set_not_compilable: by the compiler for this level.
    pub(crate) fn set_not_compilable(&self, level: CompLevel, is_osr: bool) { self.not_compilable(level, is_osr).store(true, Ordering::Relaxed); }
    /// The code that calls to the method run.
    #[inline(always)]
    pub(crate) fn code(&self) -> *const Nmethod {
        self.code.load(Ordering::Acquire)
    }
    /// Method::set_code. Calls that are linked to earlier code link themselves anew.
    pub(crate) fn set_code(&self, code: &Nmethod) {
        self.was_compiled.store(true, Ordering::Relaxed);
        let old = self.code.swap(code as *const Nmethod as *mut Nmethod, Ordering::AcqRel);
        self.from_compiled_entry.set(code);
        // SAFETY: nmethods live as long as the code cache.
        if let Some(old) = unsafe { old.as_ref() } { old.make_not_used(); }
    }
    /// InstanceKlass::add_osr_nmethod. Only the compiler thread that has the method
    /// adds one.
    ///
    /// # Safety
    /// `code` was just installed; nobody else knows it.
    pub(crate) unsafe fn add_osr_nmethod(&self, code: *mut Nmethod) {
        // SAFETY: see above.
        unsafe { (*code).osr_link = self.osr_nmethods().next().map_or(std::ptr::null(), |nm| nm); }
        self.osr_nmethods.store(code, Ordering::Release);
        // SAFETY: see above.
        let (bci, level) = unsafe { ((*code).osr_bci, (*code).level) };
        for worse in self.osr_nmethods().filter(|nm| nm.osr_bci == bci && nm.level < level) { worse.make_not_used(); }
    }
    /// Those that can be entered.
    fn osr_nmethods(&self) -> impl Iterator<Item = &Nmethod> {
        // SAFETY: nmethods live as long as the code cache.
        let first = unsafe { self.osr_nmethods.load(Ordering::Acquire).as_ref() };
        std::iter::successors(first, |nm| unsafe { nm.osr_link.as_ref() }).filter(|nm| nm.is_entrant())
    }
    /// InstanceKlass::lookup_osr_nmethod: the best there is.
    pub(crate) fn osr_nmethod(&self, bci: usize) -> Option<&Nmethod> { self.osr_nmethods().filter(|nm| nm.osr_bci == Some(bci)).max_by_key(|nm| nm.level) }
    /// TemplateTable::branch: the interpreter counts a jump back where the code with a profile
    /// does, if there is some, which it leaves for exception handlers, for example. Otherwise it
    /// counts for itself, as it doesn't profile.
    #[inline(always)]
    pub(crate) fn branched_back(&self) -> bool {
        let profiled = self.data().filter(|_| self.comp_level() == CompLevel::FullProfile || self.osr_comp_level() == CompLevel::FullProfile);
        profiled.map_or(&self.backedges, |data| &data.backedges).branched_back()
    }
    /// highest_osr_comp_level
    pub(crate) fn osr_comp_level(&self) -> CompLevel { self.osr_nmethods().map(|nm| nm.level).max().unwrap_or(CompLevel::None) }
    pub(crate) fn comp_level(&self) -> CompLevel {
        // SAFETY: nmethods live as long as the code cache, which the VM owns.
        unsafe { self.code().as_ref() }.map_or(CompLevel::None, |nm| nm.level)
    }
}

/// A copied method starts uncompiled.
impl Clone for MethodState {
    fn clone(&self) -> Self { Self::default() }
}

impl std::fmt::Debug for MethodState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MethodState({:?})", self.comp_level())
    }
}
