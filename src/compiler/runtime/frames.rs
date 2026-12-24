//! The compiled frames of a thread (HotSpot's JavaFrameAnchor and
//! frame::sender_for_compiled_frame), and its stack.
//!
//! They are on the native stack in groups: each group starts with a call from Rust
//! code through an adapter and ends with a call to Rust code, which leaves an anchor.

use super::deoptimization::{UnpackedFrame, UnpackedObject};
use crate::compiler::broker::CompileBroker;
use crate::compiler::code::{debug_info::CallInfo, nmethod::Nmethod};
use crate::runtime::jvm::JavaThread;
use crate::vm;

/// What a JavaThread has for compiled code.
#[repr(C)]
pub(crate) struct CompiledState {
    /// Set while compiled code waits for VM code.
    pub(crate) frame_anchor: *const JavaFrameAnchor,
    /// What polls read (SafepointMechanism::polling_page).
    pub(crate) polling_page: usize,
    /// Compiled code doesn't call anything with the stack pointer below this.
    pub(crate) stack_limit: usize,
    /// On-stack replacement doesn't start below this.
    osr_limit: usize,
    /// The pthread that the limits are for.
    stack_owner: libc::pthread_t,
    /// For the exception handler about to run (JavaThread::exception_oop).
    pub(crate) exception_oop: u64,
    /// Between a deoptimized frame and the interpreted ones for it (vframe_array_head).
    pub(super) unpacked_frames: Vec<UnpackedFrame>,
    /// Those that these frames need and that aren't there.
    pub(super) unpacked_objects: Vec<UnpackedObject>,
    /// For -XX:+DeoptimizeALot.
    pub(super) vm_calls: u32,
    /// The VM is going: a panic that waits for compiled frames to be left.
    pub(crate) unwinding: Option<Box<dyn std::any::Any + Send>>,
}

impl CompiledState {
    pub(crate) fn new(polling_page: usize) -> Self {
        CompiledState { polling_page, frame_anchor: std::ptr::null(), stack_limit: 0, osr_limit: 0, stack_owner: 0, exception_oop: 0, unpacked_frames: vec![], unpacked_objects: vec![], vm_calls: 0,
            unwinding: None }
    }
    /// Room for VM code that compiled code calls: HotSpot's guard zones. The frames of this VM need
    /// more than StackShadowPages.
    fn shadow_zone() -> usize { (176 << 10) + ((crate::runtime::arguments::flags().StackShadowPages as usize) << 12) }

    /// Know the stack of the thread that runs now.
    #[inline(always)]
    pub(crate) fn enter_stack(&mut self) {
        // SAFETY: no preconditions.
        let owner = unsafe { libc::pthread_self() };
        if self.stack_owner != owner { self.initialize_stack_limit(owner); }
    }

    /// Whether code for on-stack replacement can start. Unlike in HotSpot it runs above the
    /// frame that it replaces, and that again above it once the code is deoptimized. A loop
    /// that does so many times must leave the program enough of the stack.
    pub(crate) fn has_room_for_osr(&self) -> bool {
        let here = 0u8;
        &raw const here as usize > self.osr_limit
    }

    /// JavaThread::record_stack_base_and_size
    #[cold]
    fn initialize_stack_limit(&mut self, owner: libc::pthread_t) {
        let (mut base, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: the attributes of the thread itself.
        let bottom = unsafe {
            let mut attributes = std::mem::zeroed();
            assert_eq!(libc::pthread_getattr_np(owner, &mut attributes), 0, "the stack of a thread is unknown");
            libc::pthread_attr_getstack(&attributes, &mut base, &mut size);
            libc::pthread_attr_destroy(&mut attributes);
            base as usize
        };
        self.stack_limit = bottom + Self::shadow_zone();
        self.osr_limit = bottom + (size / 2).max(Self::shadow_zone());
        self.stack_owner = owner;
    }
}

/// Where the youngest frame of a group is: its stack pointer before the call to Rust
/// code, in whose frame the anchor is. The return address is below.
pub(crate) struct JavaFrameAnchor {
    pub(crate) last_sp: *mut usize,
    /// Number of interpreted frames older than the group.
    pub(crate) depth: usize,
    pub(crate) prev: *const JavaFrameAnchor,
}

/// A compiled method that waits for a call.
#[derive(Copy, Clone)]
pub(crate) struct CompiledFrame<'a> {
    /// The stack pointer before the call.
    pub(super) sp: *mut usize,
    pub(crate) nmethod: &'a Nmethod,
    pub(crate) info: CallInfo<'a>,
}

impl<'a> CompiledFrame<'a> {
    /// None if the call isn't in a compiled method: the caller is an adapter.
    ///
    /// # Safety
    /// `sp` is the stack pointer before a call that hasn't returned.
    unsafe fn at(broker: &'a CompileBroker, sp: *mut usize) -> Option<Self> {
        // SAFETY: the return address; and a slot of the frame.
        let (pc, original) = unsafe { (*sp.sub(1), |nm: &Nmethod| *sp.byte_add(nm.original_pc)) };
        let nmethod = broker.find_nmethod(pc)?;
        let pc = if pc == nmethod.deoptimization_entry() { original(nmethod) } else { pc };
        Some(CompiledFrame { sp, nmethod, info: nmethod.debug_info_at(pc) })
    }

    /// Whether it returns to the interpreter.
    pub(super) fn is_deoptimized(&self) -> bool {
        // SAFETY: the return address of the call.
        unsafe { *self.sp.sub(1) == self.nmethod.deoptimization_entry() }
    }

    /// The compiled method that called this one.
    pub(crate) fn sender(&self, thread: &'a JavaThread) -> Option<Self> {
        // SAFETY: a frame of this size with the return address above it.
        unsafe { Self::at(vm!(thread, compile_broker).as_ref()?, self.sp.byte_add(self.nmethod.frame_size).add(1)) }
    }

    /// frame::oops_do: where it has references.
    fn oops(&self) -> impl Iterator<Item = *mut u64> + 'a {
        let sp = self.sp;
        // SAFETY: slots of the frame, of its caller's for arguments, or of the stub
        // that saved the registers.
        self.info.oops().map(move |offset| unsafe { sp.byte_offset(offset as isize) as *mut u64 })
    }
}

impl JavaThread {
    /// The youngest frame of the group that `anchor` ends. None if the group has no
    /// frame (any more): an exception on its way to the adapter.
    pub(crate) fn last_compiled_frame(&self, anchor: &JavaFrameAnchor) -> Option<CompiledFrame<'_>> {
        // SAFETY: an anchor is in a frame that is still active.
        unsafe { CompiledFrame::at(vm!(self, compile_broker).as_ref()?, anchor.last_sp) }
    }

    /// All compiled frames, the youngest first.
    pub(super) fn compiled_frames(&self) -> impl Iterator<Item = CompiledFrame<'_>> {
        // SAFETY: as above.
        std::iter::successors(unsafe { self.compiled.frame_anchor.as_ref() }, |a| unsafe { a.prev.as_ref() })
            .flat_map(|anchor| std::iter::successors(self.last_compiled_frame(anchor), |f| f.sender(self)))
    }

    /// The references in all compiled frames.
    pub(crate) fn compiled_frame_oops(&self) -> Vec<*mut u64> { self.compiled_frames().flat_map(|f| f.oops()).collect() }

    /// Whether the youngest Java frame is a compiled one.
    pub(crate) fn is_in_compiled_code(&self) -> bool {
        // SAFETY: as above.
        std::iter::successors(unsafe { self.compiled.frame_anchor.as_ref() }, |a| unsafe { a.prev.as_ref() })
            .take_while(|a| a.depth == self.frames.len())
            .any(|a| self.last_compiled_frame(a).is_some())
    }
}
