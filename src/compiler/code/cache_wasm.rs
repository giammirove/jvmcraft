//! The compiled methods, as functions of WebAssembly (HotSpot's CodeCache). The addresses of their code are
//! numbers that nothing is at: `MAX_CALLS` for each method, one for each call that can return.

use super::debug_info::DebugInformation;
use super::exception_cache::ExceptionCache;
use super::nmethod::{CompiledCode, Nmethod};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::{ci::signature::Signature, runtime::adapters::AdapterLibrary, Bailout, CompLevel};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

/// What a method can have of calls, with its other addresses.
pub(crate) const MAX_CALLS: usize = 1 << 12;
/// How many times something can be compiled.
const MAX_METHODS: usize = 1 << 17;

pub(crate) struct CodeCache {
    /// By number. Null: there is none yet.
    nmethods: Box<[AtomicPtr<Nmethod>]>,
    /// Boxed: methods point to them.
    #[allow(clippy::vec_box)]
    owned: Mutex<Vec<Box<Nmethod>>>,
}

// SAFETY: complete before others see them; what they point to stays.
unsafe impl Send for CodeCache {}
unsafe impl Sync for CodeCache {}

static LAST_NUMBER: AtomicUsize = AtomicUsize::new(0);

/// The address of the code of a method that is compiled now.
pub(crate) fn reserve_code() -> Result<usize, Bailout> {
    let number = LAST_NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    if number < MAX_METHODS { Ok(number * MAX_CALLS) } else { Err("CodeCache is full") }
}

static USED: AtomicUsize = AtomicUsize::new(0);

/// How many bytes compiled code has, and how many it can have, which the browser decides (-1).
pub(crate) fn usage() -> (usize, usize) { (USED.load(Ordering::Relaxed), usize::MAX) }

impl CodeCache {
    pub(crate) fn reserve() -> std::io::Result<Self> {
        Ok(CodeCache { nmethods: (0..MAX_METHODS).map(|_| AtomicPtr::default()).collect(), owned: Mutex::default() })
    }

    /// nmethod::new_nmethod
    pub(crate) fn install(&self, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>, code: CompiledCode, _adapters: &AdapterLibrary) -> Result<*mut Nmethod, Bailout> {
        let signature = Signature::of_code(method, osr_bci);
        let mut nmethod = Box::new(Nmethod {
            method,
            level,
            osr_bci,
            osr_link: std::ptr::null(),
            code: code.begin as *const u8,
            size: code.code.len(),
            functions: code.code,
            debug_info: DebugInformation::new(&code.debug_info),
            frame_size: code.frame_size,
            unwind: code.unwind,
            deoptimization: code.deoptimization,
            original_pc: code.original_pc,
            not_entrant: AtomicBool::default(),
            exception_cache: ExceptionCache::default(),
            _objects: code.objects,
            result: signature.result,
            size_of_parameters: signature.params.iter().map(|p| p.size()).sum(),
        });
        let address: *mut Nmethod = &mut *nmethod;
        self.nmethods[nmethod.number()].store(address, Ordering::Release);
        USED.fetch_add(nmethod.size, Ordering::Relaxed);
        self.owned.lock().push(nmethod);
        crate::runtime::memory_service::track_code_cache();
        Ok(address)
    }

    /// CodeCache::find_blob: the compiled method with the address `pc` in its code.
    pub(crate) fn find(&self, pc: usize) -> Option<&Nmethod> {
        // SAFETY: null, or complete before it was stored; boxed, and never removed.
        unsafe { self.nmethods.get(pc / MAX_CALLS)?.load(Ordering::Acquire).as_ref() }
    }
}

impl Nmethod {
    pub(crate) fn number(&self) -> usize { self.code_begin() / MAX_CALLS }
}
