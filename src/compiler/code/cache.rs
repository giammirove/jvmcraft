//! The memory of compiled code and stubs (HotSpot's CodeCache).

use super::debug_info::DebugInformation;
use super::exception_cache::ExceptionCache;
use super::nmethod::{CompiledCode, Nmethod};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::{ci::signature::Signature, options::Options, runtime::{adapters::AdapterLibrary, call_linking::CallStubs}, Bailout, CompLevel};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

/// -XX:CodeCacheSegmentSize: what is allocated starts and ends with a segment.
const SEGMENT_SIZE: usize = 64;

/// ReservedCodeCacheSize. The kernel provides the pages as they are used.
fn reserved_size() -> usize { Options::get().reserved_code_cache_size }
fn segments() -> usize { reserved_size() / SEGMENT_SIZE }
fn mapping_size() -> usize { reserved_size() + segments() * size_of::<AtomicPtr<Nmethod>>() }

pub(crate) struct CodeCache {
    /// The code, and behind it the owner of each segment.
    base: *mut u8,
    allocated: Mutex<Allocated>,
    pub(crate) call_stubs: Mutex<CallStubs>,
}

/// By all VMs of the process.
static USED: AtomicUsize = AtomicUsize::new(0);

/// How many bytes compiled code and stubs have, and how many they can have.
pub(crate) fn usage() -> (usize, usize) { (USED.load(Ordering::Relaxed), reserved_size()) }

#[derive(Default)]
struct Allocated {
    bytes: usize,
    /// Boxed: methods point to them.
    #[allow(clippy::vec_box)]
    nmethods: Vec<Box<Nmethod>>,
}

// SAFETY: `base` is written only below `allocated.bytes`, under its lock, before
// the address is given out.
unsafe impl Send for CodeCache {}
unsafe impl Sync for CodeCache {}

impl CodeCache {
    pub(crate) fn reserve() -> std::io::Result<Self> {
        // SAFETY: a new anonymous mapping.
        let base = unsafe {
            libc::mmap(std::ptr::null_mut(), mapping_size(), libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0)
        };
        if base == libc::MAP_FAILED { return Err(std::io::Error::last_os_error()); }
        Ok(CodeCache { base: base as *mut u8, allocated: Mutex::default(), call_stubs: Mutex::default() })
    }

    /// The compiled method in each segment, null for other code (CodeHeap's segment map).
    fn owners(&self) -> &[AtomicPtr<Nmethod>] {
        // SAFETY: within the mapping, which starts out as zeros, and only used here.
        unsafe { std::slice::from_raw_parts(self.base.add(reserved_size()).cast(), segments()) }
    }

    /// Copy position-independent code into the cache.
    pub(crate) fn add(&self, code: &[u8]) -> Result<*const u8, Bailout> { self.copy(&mut self.allocated.lock(), code) }

    fn copy(&self, allocated: &mut Allocated, code: &[u8]) -> Result<*const u8, Bailout> {
        let start = allocated.bytes.next_multiple_of(SEGMENT_SIZE);
        if start + code.len() > reserved_size() { return Err("CodeCache is full"); }
        USED.fetch_add(start + code.len() - allocated.bytes, Ordering::Relaxed);
        allocated.bytes = start + code.len();
        crate::runtime::memory_service::track_code_cache();
        // SAFETY: within the mapping (checked above) and not given out yet.
        unsafe {
            let entry = self.base.add(start);
            std::ptr::copy_nonoverlapping(code.as_ptr(), entry, code.len());
            Ok(entry)
        }
    }

    /// nmethod::new_nmethod
    pub(crate) fn install(&self, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>, code: CompiledCode, adapters: &AdapterLibrary) -> Result<*mut Nmethod, Bailout> {
        let signature = Signature::of_code(method, osr_bci);
        let i2c = adapters.entry_for(signature.clone()).i2c(self)?;
        let mut allocated = self.allocated.lock();
        let mut nmethod = Box::new(Nmethod {
            method,
            level,
            osr_bci,
            osr_link: std::ptr::null(),
            code: self.copy(&mut allocated, &code.code)?,
            entries: code.entries,
            call_sites: code.call_sites,
            size: code.code.len(),
            debug_info: DebugInformation::new(&code.debug_info),
            frame_size: code.frame_size,
            unwind: code.unwind,
            deoptimization: code.deoptimization,
            original_pc: code.original_pc,
            faults: code.faults,
            not_entrant: AtomicBool::default(),
            exception_cache: ExceptionCache::default(),
            _objects: code.objects,
            i2c,
            result: signature.result,
            size_of_parameters: signature.params.iter().map(|p| p.size()).sum(),
        });
        let address: *mut Nmethod = &mut *nmethod;
        let start = nmethod.code_begin() - self.base as usize;
        for owner in &self.owners()[start / SEGMENT_SIZE..(start + nmethod.size).div_ceil(SEGMENT_SIZE)] {
            owner.store(address, Ordering::Release);
        }
        if Options::get().perf_map { nmethod.write_to_perf_map(); }
        allocated.nmethods.push(nmethod);
        Ok(address)
    }

    /// CodeCache::find_blob: the compiled method with the address `pc` in its code.
    /// Without a lock: every exception and every walk of a stack asks for each frame.
    pub(crate) fn find(&self, pc: usize) -> Option<&Nmethod> {
        let owner = self.owners().get(pc.wrapping_sub(self.base as usize) / SEGMENT_SIZE)?;
        // SAFETY: null, or complete before it was stored; boxed, and never removed.
        let nmethod = unsafe { owner.load(Ordering::Acquire).as_ref() }?;
        (pc < nmethod.code_begin() + nmethod.size).then_some(nmethod)
    }
}

impl Drop for CodeCache {
    fn drop(&mut self) {
        super::signals::remove(self);
        // SAFETY: the mapping made by `reserve`; the VM, and all its Java threads,
        // are gone.
        unsafe { libc::munmap(self.base as *mut libc::c_void, mapping_size()); }
    }
}
