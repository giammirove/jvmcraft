//! Exceptions in compiled code (HotSpot's Runtime1::unwind_exception,
//! SharedRuntime::raw_exception_handler_for_return_address and
//! compute_compiled_exc_handler).
//!
//! VM code leaves an exception pending. Before it returns to compiled code, it
//! replaces the return address: by that of a handler in the calling method, or of the
//! code that leaves the frame, which then comes back here for the next caller.

use super::adapters::THREAD;
use super::frames::{CompiledFrame, JavaFrameAnchor};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::asm::x86_64::Reg;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Oop;
use crate::{vm, vm_mut};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Run VM code for the compiled method whose stack pointer was `last_sp` before the
/// call. The return address is below.
///
/// # Safety
/// Called on the thread itself, directly from such a call.
pub(super) unsafe fn enter_vm(thread: *mut JavaThread, last_sp: *mut usize, run: impl FnOnce(&mut JavaThread) -> u64) -> u64 {
    // SAFETY: see above.
    let (thread, return_address) = unsafe { (&mut *thread, last_sp.sub(1)) };
    let anchor = JavaFrameAnchor { last_sp, depth: thread.frames.len(), prev: thread.compiled.frame_anchor };
    thread.compiled.frame_anchor = &anchor;
    // JavaThread::unwind_for_shutdown can't unwind compiled frames.
    let result = catch_unwind(AssertUnwindSafe(|| run(thread))).unwrap_or_else(|panic| {
        thread.compiled.unwinding = Some(panic);
        0
    });
    if thread.has_pending() || thread.compiled.unwinding.is_some() {
        // SAFETY: as above. It may have been replaced since the call.
        unsafe { *return_address = thread.exception_continuation(&anchor).unwrap_or(*return_address); }
    }
    thread.compiled.frame_anchor = anchor.prev;
    result
}

const _: () = assert!(matches!(THREAD, Reg::R15));

/// Declares code to jump to with the return address on top of the stack, as a method
/// is entered. It runs `$run` as if the caller had called that.
macro_rules! entry_for_caller {
    ($(#[$doc:meta])* $name:ident, $run:expr) => {
        $(#[$doc])*
        #[unsafe(naked)]
        pub(crate) unsafe extern "C" fn $name() {
            unsafe extern "C" fn run(thread: *mut JavaThread, last_sp: *mut usize) -> u64 {
                let run: fn(&mut JavaThread) -> u64 = $run;
                // SAFETY: called by the code below.
                unsafe {
                    $crate::compiler::runtime::exceptions::enter_vm(thread, last_sp, |thread| {
                        let result = run(thread);
                        thread.deoptimize_a_lot();
                        result
                    })
                }
            }
            std::arch::naked_asm!(
                "mov rdi, r15",
                "lea rsi, [rsp + 8]",
                "sub rsp, 8",
                "call {run}",
                "add rsp, 8",
                // The caller takes a result from the register for its type.
                "movq xmm0, rax",
                "ret",
                run = sym run,
            )
        }
    };
}

pub(super) use entry_for_caller;

entry_for_caller!(
    /// Where a method goes that has left its frame with an exception pending.
    unwind_exception, |_| 0);
entry_for_caller!(
    /// For a method that has no room for its frame.
    throw_stack_overflow, |thread| thread.throw("java/lang/StackOverflowError", None));

/// For an interface call to an object of a class that doesn't implement it: entered as those
/// of `entry_for_caller`, with the receiver in rsi and the interface in rax.
#[unsafe(naked)]
pub(super) unsafe extern "C" fn throw_incompatible_class_change() {
    unsafe extern "C" fn run(thread: *mut JavaThread, last_sp: *mut usize, receiver: *const Oop, interface: *const ClassFile) -> u64 {
        // SAFETY: called by the code below. The receiver is alive, and classes stay.
        unsafe {
            let (class, interface) = ((*receiver).klass.get().expect("the class of an object"), &*interface);
            enter_vm(thread, last_sp, |thread| {
                thread.throw_not_implemented(class.get_name(), interface.get_name());
                thread.deoptimize_a_lot();
                0
            })
        }
    }
    std::arch::naked_asm!(
        "mov rdx, rsi",
        "mov rcx, rax",
        "mov rdi, r15",
        "lea rsi, [rsp + 8]",
        "sub rsp, 8",
        "call {run}",
        "add rsp, 8",
        "ret",
        run = sym run,
    )
}

impl JavaThread {
    /// Where the exception that is pending goes on. None: with the caller, an adapter.
    fn exception_continuation(&mut self, anchor: &JavaFrameAnchor) -> Option<usize> {
        let class = if self.compiled.unwinding.is_none() { self.pending_exception_class() } else { None };
        // SAFETY: the return address of the call.
        let pc = unsafe { *anchor.last_sp.sub(1) };
        if let Some(class) = class {
            let nmethod = vm!(self, compile_broker).as_ref()?.find_nmethod(pc)?;
            if let Some(continuation) = nmethod.exception_cache.get(class, pc) {
                // Only a handler takes it; otherwise it stays pending.
                if continuation != nmethod.unwind_entry() { self.compiled.exception_oop = self.pending_exception.take().expect("an exception"); }
                return Some(continuation);
            }
        }
        let frame = self.last_compiled_frame(anchor)?;
        // SAFETY: compiled code stays; this lets go of the thread.
        let frame: CompiledFrame<'static> = unsafe { std::mem::transmute(frame) };
        if self.compiled.unwinding.is_none() {
            let mut recursive_exception = false;
            let handler = self.find_exception_handler(&frame, &mut recursive_exception);
            // The interpreter looks for the handler again.
            if handler.is_some() && frame.is_deoptimized() { return Some(frame.nmethod.deoptimization_entry()); }
            // The exception leaves these methods.
            let mut locks = frame.info.locks();
            if let Some((depth, _)) = handler { locks.truncate(depth); }
            // The next one goes there at once if there is nothing else to do.
            if !recursive_exception && !frame.is_deoptimized() && locks.iter().all(Option::is_none) {
                let class = class.expect("the class of an exception");
                frame.nmethod.exception_cache.add(class, pc, handler.map_or(frame.nmethod.unwind_entry(), |(_, pc)| pc));
            }
            for offset in locks.iter().flatten() {
                // SAFETY: a slot of the frame, set before anything can throw. The
                // exception may come from unlocking it: then it isn't locked.
                let _ = self.monitor_exit(unsafe { *(frame.sp.byte_offset(*offset as isize) as *const u64) });
            }
            if let Some((_, pc)) = handler {
                self.compiled.exception_oop = self.pending_exception.take().expect("an exception");
                return Some(pc);
            }
        }
        Some(frame.nmethod.unwind_entry())
    }

    fn pending_exception_class(&self) -> Option<*const ClassFile> {
        Some(vm!(self, heap).get_obj_view(self.pending_exception?).ok()?.klass() as *const ClassFile)
    }

    /// The index of the position whose method handles the pending exception, and the code
    /// that does. `recursive_exception`: the search has thrown another one.
    fn find_exception_handler(&mut self, frame: &CompiledFrame<'static>, recursive_exception: &mut bool) -> Option<(usize, usize)> {
        if frame.info.handlers().len() == 0 { return None; }
        let mut positions = frame.info.positions().enumerate();
        let (mut depth, (mut method, mut bci)) = positions.next()?;
        loop {
            let klass = match self.klass_with_supers(self.pending_exception?) {
                Ok(klass) => klass,
                Err(e) => {
                    *recursive_exception = true;
                    self.set_pending_report(&e);
                    return None;
                }
            };
            // SAFETY: a method outlives its code, and classes stay as long as the VM.
            let (code, klass) = unsafe { ((*method).get_code()?, &*klass) };
            match code.exception_handler_for(vm_mut!(self, class_loader), bci as u16, klass) {
                Ok(Some(handler)) => match frame.nmethod.handler_entry(frame.info, depth, handler as usize) {
                    Some(pc) => return Some((depth, pc)),
                    // Unlocking the method's own lock isn't covered by its handlers.
                    None => (depth, (method, bci)) = positions.next()?,
                },
                Ok(None) => (depth, (method, bci)) = positions.next()?,
                // As in the interpreter: thrown at that handler.
                Err((handler, e)) => {
                    *recursive_exception = true;
                    self.set_pending_report(&e);
                    bci = handler as usize;
                }
            }
        }
    }

    pub(super) fn throw(&mut self, class: &str, message: Option<&str>) -> u64 {
        self.pending_exception = Some(match message {
            Some(message) => self.alloc_exception_msg(class, message),
            None => self.alloc_exception(class),
        }.0);
        0
    }
    pub(super) fn set_pending_report(&mut self, e: &color_eyre::eyre::Report) {
        self.pending_exception = Some(self.report_to_exception(e).0);
    }
}
