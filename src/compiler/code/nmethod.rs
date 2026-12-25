//! The compiled code of a method (HotSpot's nmethod).

use super::debug_info::{CallInfo, DebugInformation};
use super::exception_cache::ExceptionCache;
use super::super::{ci::signature::BasicType, CompLevel};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::objects::ObjectConstant;
use crate::compiler::dependencies::Dependency;
#[cfg(target_arch = "x86_64")]
use crate::compiler::runtime::{call_linking::{CallSite, Entries}, stubs::I2cAdapter};
use crate::runtime::{arena::UNPACKED_SLOTS, frame::UNPACKED_FRAMES};
#[cfg(target_arch = "x86_64")]
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a compiler returns.
#[derive(Default)]
pub(crate) struct CompiledCode {
    /// Position-independent machine code. On-stack replacement enters at its start.
    #[cfg(target_arch = "x86_64")]
    pub(crate) code: Vec<u8>,
    #[cfg(target_family = "wasm")]
    pub(crate) code: crate::compiler::asm::wasm::Functions,
    /// Its address (`reserve_code`), from which the others count.
    #[cfg(target_family = "wasm")]
    pub(crate) begin: usize,
    #[cfg(target_arch = "x86_64")]
    pub(crate) entries: Entries,
    /// By ascending address.
    #[cfg(target_arch = "x86_64")]
    pub(crate) call_sites: Vec<CallSite>,
    /// Of each call, by ascending address.
    pub(crate) debug_info: Vec<DebugInfo>,
    /// Bytes from the stack pointer to the return address.
    pub(crate) frame_size: usize,
    /// Where in the code the frame is left if an exception is pending.
    pub(crate) unwind: usize,
    /// Where in the code a frame is left for the interpreter (HotSpot's deopt handler).
    pub(crate) deoptimization: usize,
    /// Where the frame keeps the address that it goes on at, once it is deoptimized.
    pub(crate) original_pc: usize,
    /// By ascending address: accesses of objects that can be null and polls, and where the code
    /// goes on if they fault (ImplicitExceptionTable and SafepointBlob).
    #[cfg(target_arch = "x86_64")]
    pub(crate) faults: Vec<(Range<usize>, usize)>,
    /// What the code assumes about the loaded classes.
    pub(crate) dependencies: Vec<Dependency>,
    /// Those whose references it loads.
    pub(crate) objects: Vec<ObjectConstant>,
}

/// About a frame that waits for a call (HotSpot's PcDesc and OopMap).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DebugInfo {
    /// The return address of the call, from the start of the code.
    pub(crate) pc_offset: usize,
    /// The method and its bytecode in progress, and those of the calls that it is inlined
    /// in: the last is the compiled method itself.
    pub(crate) positions: Box<[(*const MethodInfo, usize)]>,
    /// By position: where the object is that a synchronized method has locked, as in `oops`.
    pub(crate) locks: Box<[Option<i32>]>,
    /// Where references are: bytes from the stack pointer before the call. The
    /// registers that the callee saved are below it.
    pub(crate) oops: Box<[i32]>,
    /// The exception handlers of the bytecodes: the index of the position, the bci of the
    /// handler, and where in the code an exception goes to it from here
    /// (ExceptionHandlerTable).
    pub(crate) handlers: Box<[((usize, usize), usize)]>,
    /// By position. None at all: the frame can't be deoptimized here. Only an exception
    /// comes back, and nothing here handles it.
    pub(crate) states: Box<[FrameState]>,
    /// Objects of these states that aren't there.
    pub(crate) objects: Box<[ObjectValue]>,
}

impl DebugInfo {
    /// Whether the interpreter's frames fit into the reserve that they have.
    pub(crate) fn can_be_unpacked(&self) -> bool {
        // SAFETY: a method outlives its code.
        let slots = |&(method, _): &(*const MethodInfo, usize)| unsafe { (*method).get_code() }
            .map_or(0, |code| code.get_max_locals() as usize + (code.get_max_stack() as usize).max(16));
        self.positions.len() <= UNPACKED_FRAMES && self.positions.iter().map(slots).sum::<usize>() <= UNPACKED_SLOTS
    }
}

/// The boxes of the numbers from `low`, in a constant array (TypeAryPtr::is_autobox_cache).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct BoxCache {
    /// The address of the reference to it, in a static field.
    pub(crate) array: usize,
    /// Of the boxes.
    pub(crate) class: *const ClassFile,
    pub(crate) low: i64,
}

/// What an object would have (ScopeDesc's ObjectValue): the interpreter needs it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ObjectValue {
    pub(crate) class: *const ClassFile,
    /// Of an array.
    pub(crate) length: Option<usize>,
    /// The number of the field in the layout, or of the element. The others are 0.
    pub(crate) fields: Box<[(usize, BasicType, ValueSource)]>,
    /// Of a box that `valueOf` gave (AutoBoxObjectValue): it is taken from there if it is in it.
    pub(crate) cache: Option<BoxCache>,
}

/// What the interpreter needs to go on (ScopeDesc).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FrameState {
    /// None: dead, or the second half of the one before.
    pub(crate) locals: Box<[Option<(BasicType, ValueSource)>]>,
    pub(crate) stack: Box<[(BasicType, ValueSource)]>,
    pub(crate) resume: Resume,
    /// Of `DebugInfo::objects`, those that the interpreter has locked, the first one first
    /// (MonitorValue::eliminated), and whether that is as the synchronized method itself.
    pub(crate) locked: Box<[(bool, usize)]>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ValueSource {
    Constant(u64),
    /// Bytes from the stack pointer, as in `DebugInfo::oops`.
    Frame(i32),
    /// One of `DebugInfo::objects`.
    Object(usize),
}

/// Where the interpreter goes on, unless an exception came.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Resume {
    /// At the bytecode.
    Reexecute,
    /// Behind it, with the result of the call on the stack. A call to the VM has it in
    /// another register.
    After { result: BasicType, in_vm_result: bool },
    /// Behind a return: the interpreter goes on in the caller. The call to the VM has only
    /// registered a finalizer.
    Return,
    /// Behind it: the frame above is that of the method it calls.
    Call,
    /// Nowhere: the call returns only by an exception, or is a leaf (`VmCall::is_leaf`).
    Throw,
}

/// Installed code. It lives as long as the code cache.
pub(crate) struct Nmethod {
    pub(crate) method: *const MethodInfo,
    pub(crate) level: CompLevel,
    /// The loop that on-stack replacement enters. None: calls enter the method.
    pub(crate) osr_bci: Option<usize>,
    /// The next one of the method's OSR nmethods.
    pub(crate) osr_link: *const Nmethod,
    pub(super) code: *const u8,
    #[cfg(target_family = "wasm")]
    pub(crate) functions: crate::compiler::asm::wasm::Functions,
    #[cfg(target_arch = "x86_64")]
    pub(crate) entries: Entries,
    #[cfg(target_arch = "x86_64")]
    pub(crate) call_sites: Vec<CallSite>,
    pub(super) size: usize,
    /// How the interpreter calls it.
    #[cfg(target_arch = "x86_64")]
    pub(crate) i2c: I2cAdapter,
    pub(crate) result: BasicType,
    /// Slots of its parameters on the interpreter's stack.
    pub(crate) size_of_parameters: usize,
    pub(super) debug_info: DebugInformation,
    pub(crate) frame_size: usize,
    pub(super) unwind: usize,
    pub(super) deoptimization: usize,
    pub(crate) original_pc: usize,
    #[cfg(target_arch = "x86_64")]
    pub(super) faults: Vec<(Range<usize>, usize)>,
    pub(super) not_entrant: AtomicBool,
    pub(crate) exception_cache: ExceptionCache,
    /// Kept for the code.
    pub(super) _objects: Vec<ObjectConstant>,
}

/// NMethodState_lock: for what a method has as its code and as its entry, which must fit together. Otherwise
/// code that is invalidated as soon as it can be entered could become the entry afterwards.
pub(crate) static NMETHOD_STATE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

impl Nmethod {
    pub(crate) fn is_entrant(&self) -> bool { !self.not_entrant.load(Ordering::Acquire) }
    /// nmethod::make_not_entrant: nothing calls it any more. Frames that it has go on.
    pub(crate) fn make_not_entrant(&self) {
        let _lock = NMETHOD_STATE_LOCK.lock();
        if self.not_entrant.swap(true, Ordering::AcqRel) { return; }
        // SAFETY: a method outlives its code.
        unsafe { &*self.method }.compilation.code_was_invalidated(self);
        self.invalidate_entry();
    }
    /// nmethod::make_not_used: there is better code. Unlike `make_not_entrant` this isn't
    /// held against the method.
    pub(crate) fn make_not_used(&self) {
        if !self.not_entrant.swap(true, Ordering::AcqRel) { self.invalidate_entry(); }
    }
    pub(crate) fn size(&self) -> usize { self.size }
    pub(crate) fn code_begin(&self) -> usize { self.code as usize }
    /// CodeCache::write_perf_map. Best effort, as there.
    #[cfg(target_arch = "x86_64")]
    pub(super) fn write_to_perf_map(&self) {
        use std::io::Write;
        // SAFETY: a method outlives its code, and the holder its method.
        let (method, class) = unsafe { (&*self.method, (*self.method).holder().as_ref()) };
        let class = class.map_or("?", |c| c.get_name()).replace('/', ".");
        let mark = if self.osr_bci.is_some() { "%" } else { "" };
        let path = format!("/tmp/perf-{}.map", std::process::id());
        // Nothing follows a link that somebody else has put there.
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(path) {
            let _ = writeln!(file, "{:x} {:x} {mark}{class}::{}{}", self.code_begin(), self.size, method.get_name(), method.get_descriptor());
        }
    }
    /// nmethod::continuation_for_implicit_null_exception and SharedRuntime::get_poll_stub: where the
    /// code goes on after a fault at `pc`. None: none is expected there.
    #[cfg(target_arch = "x86_64")]
    pub(crate) fn continuation_for_fault(&self, pc: usize) -> Option<usize> {
        let at = pc - self.code_begin();
        let i = self.faults.partition_point(|(access, _)| access.end <= at);
        self.faults.get(i).filter(|(access, _)| access.contains(&at)).map(|&(_, to)| self.code_begin() + to)
    }
    /// The address to return to instead, for a frame that the interpreter shall go on with.
    pub(crate) fn deoptimization_entry(&self) -> usize { self.code_begin() + self.deoptimization }
    /// For the call that returns to `pc`.
    pub(crate) fn debug_info_at(&self, pc: usize) -> CallInfo<'_> { self.debug_info.at(pc - self.code_begin()) }
    /// The code for an exception that `info`'s call throws and the handler at `bci`
    /// catches, in the method of the position with the index `depth`.
    pub(crate) fn handler_entry(&self, info: CallInfo<'_>, depth: usize, bci: usize) -> Option<usize> {
        info.handlers().find(|h| h.0 == (depth, bci)).map(|h| self.code_begin() + h.1)
    }
    /// Code that leaves its frame, with the stack pointer as at a call
    /// (Runtime1::unwind_exception).
    pub(crate) fn unwind_entry(&self) -> usize { self.code_begin() + self.unwind }
}
