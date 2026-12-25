//! The compiled frames of a thread (HotSpot's JavaFrameAnchor and
//! frame::sender_for_compiled_frame), and its stack.
//!
//! They are on the native stack in groups: each group starts with a call from Rust
//! code through an adapter and ends with a call to Rust code, which leaves an anchor.

use super::deoptimization::{UnpackedFrame, UnpackedObject};
use super::stubs::MachineState;
use crate::compiler::broker::CompileBroker;
use crate::compiler::ci::signature::BasicType;
use crate::compiler::code::{debug_info::CallInfo, nmethod::{Nmethod, ValueSource}};
use crate::runtime::{jvm::JavaThread, safepoint::WorldLock};
use crate::runtime::vframe::{StackValue, StackValues};
use crate::runtime::jvm::vm;

/// What a JavaThread has for compiled code.
#[repr(C)]
pub(crate) struct CompiledState {
    /// Set while compiled code waits for VM code.
    pub(crate) frame_anchor: *const JavaFrameAnchor,
    pub(crate) machine: MachineState,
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
    pub(crate) fn new(world: &WorldLock) -> Self {
        CompiledState { machine: MachineState::new(world), frame_anchor: std::ptr::null(), exception_oop: 0, unpacked_frames: vec![], unpacked_objects: vec![], vm_calls: 0, unwinding: None }
    }
    /// Whether there is enough of the stack to enter compiled code, and the thread has linked it if it has to.
    /// Otherwise the interpreter runs the method.
    #[inline(always)]
    pub(crate) fn can_enter(&mut self, nmethod: &Nmethod) -> bool { self.machine.can_enter(nmethod, self.frame_anchor) }
    pub(crate) fn can_enter_osr(&mut self, nmethod: &Nmethod) -> bool { self.machine.can_enter_osr(nmethod, self.frame_anchor) }
    /// The interpreter runs a loop of the method that has this code.
    pub(crate) fn missed_in_loop(&mut self, nmethod: &Nmethod) { self.machine.missed_in_loop(nmethod); }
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

    /// compiledVFrame::locals and expressions, of a method that has `depth` others inlined down to
    /// the call. None are known if the frame can't go on in the interpreter.
    pub(crate) fn values(&self, depth: usize) -> StackValues {
        let states = self.info.unpack().states;
        let Some(state) = states.get(depth) else { return StackValues::default() };
        let value = |ty: BasicType, source: &ValueSource| {
            let slot = self.nmethod.read(self.sp as *const u64, source, ty);
            if ty == BasicType::Object { StackValue::Object(slot.as_ref()) } else { StackValue::Bits(slot.0) }
        };
        StackValues {
            locals: state.locals.iter().map(|local| local.as_ref().map_or(StackValue::Dead, |(ty, source)| value(*ty, source))).collect(),
            operands: state.stack.iter().flat_map(|(ty, source)| std::iter::repeat_n(value(*ty, source), ty.size())).collect(),
        }
    }

    /// compiledVFrame::locals: the references in the locals of a method, which has `depth` others
    /// inlined down to the call. None are known if the frame can't go on in the interpreter.
    pub(crate) fn local_references(&self, depth: usize) -> Vec<u64> {
        let states = self.info.unpack().states;
        let Some(state) = states.get(depth) else { return vec![] };
        state.locals.iter().flatten().filter_map(|&(ty, source)| match source {
            // SAFETY: a slot of the frame.
            ValueSource::Frame(offset) if ty == BasicType::Object => Some(unsafe { *(self.sp.byte_offset(offset as isize) as *const u64) }),
            _ => None,
        }).collect()
    }

    /// The object that a synchronized method has locked, `depth` as above; or 0
    pub(crate) fn synchronized_object(&self, depth: usize) -> u64 {
        // SAFETY: a slot of the frame.
        self.info.locks().get(depth).copied().flatten().map_or(0, |offset| unsafe { *(self.sp.byte_offset(offset as isize) as *const u64) })
    }

    /// The first of some locals that the frame has; or 0
    pub(crate) fn first_reference_of(&self, depth: usize, locals: &[usize]) -> u64 {
        let states = self.info.unpack().states;
        let Some(state) = states.get(depth) else { return 0 };
        locals.iter().find_map(|&local| match state.locals.get(local).cloned().flatten()? {
            // SAFETY: as above.
            (BasicType::Object, ValueSource::Frame(offset)) => Some(unsafe { *(self.sp.byte_offset(offset as isize) as *const u64) }),
            _ => None,
        }).unwrap_or(0)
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

    /// CloseScopedMemoryClosure: the youngest Java frame goes on in the interpreter if it is a
    /// compiled one, as it may have checked already that a memory session is open.
    ///
    /// # Safety
    /// The thread doesn't run compiled code meanwhile.
    pub(crate) unsafe fn deoptimize_last_frame(&self) {
        if !self.is_in_compiled_code() { return; }
        // SAFETY: see above.
        if let Some(frame) = self.compiled_frames().next() { unsafe { frame.deoptimize(); } }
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
