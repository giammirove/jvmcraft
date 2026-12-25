//! Virtual frames: the Java methods active on a thread, whatever executes them
//! (HotSpot's vframeStream, runtime/vframe.hpp).
//!
//! Code that asks which methods are running (stack traces, caller lookups) uses
//! these. Code that needs the slots of an interpreted activation, like the
//! collector, uses `FrameStack` itself.

use crate::class_loader::methods::MethodInfo;
use crate::native::native_args::NativeFrame;
#[cfg(jit)]
use crate::compiler::runtime::frames::{CompiledFrame, JavaFrameAnchor};
use crate::runtime::frame::Frame;
use crate::runtime::jvm::JavaThread;
use crate::runtime::oopmap::cache::StoppedAt;
use crate::runtime::types::Slot;
use crate::utils::ju4;

/// What a local variable or an operand has (StackValue). Its type isn't known further.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StackValue {
    Object(ju4),
    Bits(u64),
    /// Only compiled code knows it.
    #[cfg_attr(not(jit), allow(dead_code))]
    Dead,
}

/// vframe::locals and expressions
#[derive(Default)]
pub(crate) struct StackValues { pub(crate) locals: Vec<StackValue>, pub(crate) operands: Vec<StackValue> }

pub(crate) enum VFrame<'a> {
    Interpreted(&'a Frame),
    #[cfg(jit)]
    /// `depth`: how many methods are inlined in this one, down to the call.
    Compiled { method: &'a MethodInfo, bci: usize, frame: CompiledFrame<'a>, depth: usize },
    /// A native method: class, name and descriptor. `lock`: what a synchronized one has locked, or 0.
    Native { method: [&'a str; 3], lock: ju4 },
}

impl<'a> VFrame<'a> {
    /// None for a native one, and an interpreted one that was made without its method.
    pub(crate) fn method(&self) -> Option<&'a MethodInfo> {
        match *self {
            // SAFETY: methods stay as long as the VM.
            VFrame::Interpreted(f) => unsafe { f.method_ptr().as_ref() },
            #[cfg(jit)]
            VFrame::Compiled { method, .. } => Some(method),
            VFrame::Native { .. } => None,
        }
    }
    pub(crate) fn class_name(&self) -> &'a str {
        match *self {
            VFrame::Interpreted(f) => f.get_classname(),
            // SAFETY: the holder outlives its method.
            #[cfg(jit)]
            VFrame::Compiled { method, .. } => unsafe { (*method.holder()).get_name() },
            VFrame::Native { method: [class, ..], .. } => class,
        }
    }
    pub(crate) fn method_name(&self) -> &'a str {
        match *self {
            VFrame::Interpreted(f) => f.get_method_name(),
            #[cfg(jit)]
            VFrame::Compiled { method, .. } => method.get_name(),
            VFrame::Native { method: [_, name, _], .. } => name,
        }
    }
    pub(crate) fn descriptor(&self) -> &'a str {
        match *self {
            VFrame::Interpreted(f) => f.get_method_type(),
            #[cfg(jit)]
            VFrame::Compiled { method, .. } => method.get_descriptor(),
            VFrame::Native { method: [.., desc], .. } => desc,
        }
    }
    pub(crate) fn bci(&self) -> usize {
        match *self {
            VFrame::Interpreted(f) => f.pc,
            #[cfg(jit)]
            VFrame::Compiled { bci, .. } => bci,
            VFrame::Native { .. } => 0,
        }
    }
    /// Its values, in the middle of a call. A native method has none.
    pub(crate) fn values(&self, thread: &JavaThread) -> StackValues {
        match self {
            VFrame::Interpreted(frame) => frame.values(thread.arena.buf()).unwrap_or_default(),
            #[cfg(jit)]
            VFrame::Compiled { frame, depth, .. } => frame.values(*depth),
            VFrame::Native { .. } => StackValues::default(),
        }
    }
    pub(crate) fn is_native(&self) -> bool { matches!(self, VFrame::Native { .. }) }
}

impl Frame {
    /// interpretedVFrame::stack_data
    fn values(&self, slots: &[Slot]) -> Option<StackValues> {
        // SAFETY: methods and their classes stay as long as the VM.
        let (method, class) = unsafe { (self.method_ptr().as_ref()?, self.class_file_ptr().as_ref()?) };
        let map = class.mask_for(method, StoppedAt::Within(self.pc))?;
        let value = |slot: Slot, is_reference: bool| if is_reference { StackValue::Object(slot.as_ref()) } else { StackValue::Bits(slot.0) };
        // The arguments of the call are the callee's by now.
        let operands = &slots[self.stack_start..self.stack_top];
        Some(StackValues {
            locals: slots[self.local_start..][..self.local_len].iter().enumerate().map(|(i, &slot)| value(slot, map.local_refs.contains(&i))).collect(),
            operands: operands.iter().take(map.stack_height).enumerate().map(|(i, &slot)| value(slot, map.stack_refs.contains(&i))).collect(),
        })
    }
}

/// `Class.method(descriptor):bci`
impl std::fmt::Display for VFrame<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}{}:{}", self.class_name(), self.method_name(), self.descriptor(), self.bci())
    }
}

/// The activations of a thread, the youngest first.
pub(crate) struct VframeStream<'a> {
    thread: &'a JavaThread,
    /// In the middle of a group of compiled frames: the next one, and the index of its
    /// next position.
    #[cfg(jit)]
    compiled: Option<(CompiledFrame<'a>, usize)>,
    /// The next group of compiled frames.
    #[cfg(jit)]
    anchor: *const JavaFrameAnchor,
    /// Interpreted frames not visited yet.
    remaining: usize,
    native: *const NativeFrame,
}

impl<'a> Iterator for VframeStream<'a> {
    type Item = VFrame<'a>;

    fn next(&mut self) -> Option<VFrame<'a>> {
        #[cfg(jit)]
        if let Some((frame, index)) = self.compiled.take().or_else(|| Some((self.next_compiled_group()?, 0))) {
            let mut positions = frame.info.positions().skip(index);
            let (method, bci) = positions.next().expect("a position");
            let is_last = positions.len() == 0;
            self.compiled = if is_last { frame.sender(self.thread).map(|f| (f, 0)) } else { Some((frame, index + 1)) };
            // SAFETY: a method outlives its code.
            return Some(VFrame::Compiled { method: unsafe { &*method }, bci, frame, depth: index });
        }
        // SAFETY: a NativeFrame outlives the native call it describes.
        if let Some(native) = unsafe { self.native.as_ref() }.filter(|n| n.depth >= self.remaining) {
            self.native = native.prev;
            // SAFETY: a LinkedNative and its strings live as long as the VM, and the lock as long as the frame.
            return Some(unsafe { VFrame::Native { method: (*native.linked).method.map(|s| &*s), lock: native.lock.as_ref().map_or(0, |lock| lock.get()) } });
        }
        self.remaining = self.remaining.checked_sub(1)?;
        Some(VFrame::Interpreted(&self.thread.frames[self.remaining]))
    }
}

#[cfg(jit)]
impl<'a> VframeStream<'a> {
    /// The first of the next group of compiled frames, if it is younger than the
    /// next interpreted and native ones. One that has none any more, as its only frame went on
    /// in the interpreter, can have others of the same age behind it.
    fn next_compiled_group(&mut self) -> Option<CompiledFrame<'a>> {
        loop {
            // SAFETY: an anchor is in a frame that is still active.
            let anchor = unsafe { self.anchor.as_ref() }.filter(|a| a.depth >= self.remaining)?;
            // Both are on the native stack, which grows down.
            if !self.native.is_null() && (self.native as usize) < std::ptr::from_ref(anchor) as usize { return None; }
            self.anchor = anchor.prev;
            let first = self.thread.last_compiled_frame(anchor);
            if first.is_some() { return first; }
        }
    }
}

impl JavaThread {
    pub(crate) fn vframes(&self) -> VframeStream<'_> {
        VframeStream {
            thread: self,
            #[cfg(jit)]
            compiled: None,
            #[cfg(jit)]
            anchor: self.compiled.frame_anchor,
            remaining: self.frames.len(),
            native: self.native_frame,
        }
    }

    /// The activations that run bytecode: `vframes` without native methods.
    pub(crate) fn java_vframes(&self) -> impl Iterator<Item = VFrame<'_>> {
        self.vframes().filter(|f| !f.is_native())
    }
}
