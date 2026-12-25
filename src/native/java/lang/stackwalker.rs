//! The native methods behind java.lang.StackWalker (HotSpot's prims/stackwalk.cpp).

use crate::class_loader::methods::MethodInfo;
use crate::native::native_args::NativeArgs;
use crate::runtime::constants::{MN_CALLER_SENSITIVE, MN_HIDDEN_MEMBER, MN_IS_CONSTRUCTOR, MN_IS_METHOD};
use crate::runtime::jvm::*;
use crate::runtime::oopmap::bytecodes::instruction_length_at;
use crate::runtime::types::Slot;
use crate::runtime::vframe::{StackValue, StackValues, VFrame};
use crate::utils::ju4;
use color_eyre::eyre::{eyre, Result};

const CLASS_INFO_ONLY: i32 = 0x2;
const SHOW_HIDDEN_FRAMES: i32 = 0x20;
const FILL_LIVE_STACK_FRAMES: i32 = 0x100;
const PRIMITIVE_SLOT: &str = "java/lang/LiveStackFrameInfo$PrimitiveSlot64";
/// LiveStackFrameInfo.mode
const MODE_INTERPRETED: i32 = 1;
const MODE_COMPILED: i32 = 2;
/// JVM_RECOGNIZED_METHOD_MODIFIERS
const RECOGNIZED_METHOD_MODIFIERS: i32 = 0x1dff;

/// A walk in progress (JavaFrameStream). Java code has its address, the anchor. What the
/// walk calls is above the frames that it visits, so these are counted from the oldest.
pub(crate) struct FrameStream {
  /// Including the current one.
  remaining: usize,
  /// The one that the thread had begun before.
  outer: *mut FrameStream,
}

/// What a LiveStackFrameInfo has besides the method and bci.
struct LiveFrame { mode: i32, values: StackValues, monitors: Vec<ju4> }

impl JavaThread {
  /// AbstractStackWalker.callStackWalk(mode, skipframes, contScope, continuation, bufferSize,
  /// startIndex, frames): StackWalk::walk.
  pub(crate) fn nat_call_stack_walk(&mut self, args: &NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<Slot> {
    let [mode, skip_frames, _, _, buffer_size, start_index, frames] = args.params[..] else { unreachable!("seven parameters") };
    let (walker, frames) = (args.recv().as_ref(), self.non_null_ref(frames.as_ref())?);
    let (buffer_size, start_index) = (buffer_size.as_int() as usize, start_index.as_int() as usize);
    if vm!(self, heap).get_array_view(frames)?.len() < buffer_size {
      return Err(eyre!(self.throw_exception_msg("java/lang/IllegalArgumentException", "not enough space in buffers")));
    }
    // Here, as `fill_frame` has references that aren't in roots when it makes some.
    let [mut walker, mut frames] = self.init_class_with("java/lang/invoke/ResolvedMethodName", [walker, frames])?;
    if mode.as_int() & FILL_LIVE_STACK_FRAMES != 0 { [walker, frames] = self.init_class_with(PRIMITIVE_SLOT, [walker, frames])?; }
    let mut stream = FrameStream { remaining: (self.vframes().count() - self.frames_of_the_walker()?).saturating_sub(skip_frames.as_int() as usize), outer: self.stack_walk };
    let mut found = 0;
    if stream.remaining > 0 {
      found = self.fill_in_frames(&mut stream, mode.as_int(), buffer_size, start_index, frames)?;
      if found == 0 { return Err(eyre!(self.throw_exception_msg("java/lang/InternalError", "stack walk: decode failed"))); }
    }
    self.stack_walk = &mut stream;
    let result = self.call_and_resolve_method_unbox("java/lang/StackStreamFactory$AbstractStackWalker", "doStackWalk", "(JIIII)Ljava/lang/Object;", &[
      Slot::obj_ref(walker), Slot::long(self.stack_walk as i64), skip_frames, Slot::int(found as i32),
      Slot::int(start_index as i32), Slot::int((start_index + found) as i32),
    ]);
    self.stack_walk = stream.outer;
    result
  }

  /// AbstractStackWalker.fetchStackFrames(mode, anchor, lastBatchFrameCount, bufferSize,
  /// startIndex, frames): StackWalk::fetchNextBatch.
  pub(crate) fn nat_fetch_stack_frames(&mut self, args: &NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<Slot> {
    let [mode, anchor, last_batch_count, buffer_size, start_index, frames] = args.params[..] else { unreachable!("six parameters") };
    let frames = self.non_null_ref(frames.as_ref())?;
    let (buffer_size, start_index) = (buffer_size.as_int() as usize, start_index.as_int() as usize);
    if vm!(self, heap).get_array_view(frames)?.len() < buffer_size {
      return Err(eyre!(self.throw_exception_msg("java/lang/IllegalArgumentException", "not enough space in buffers")));
    }
    // SAFETY: each is in the frame of a `nat_call_stack_walk` that is active.
    let mut streams = std::iter::successors(unsafe { self.stack_walk.as_mut() }, |s| unsafe { s.outer.as_mut() });
    let Some(stream) = streams.find(|s| &raw const **s as i64 == anchor.as_long()) else {
      return Err(eyre!(self.throw_exception_msg("java/lang/InternalError", "doStackWalk: corrupted buffers")));
    };
    if buffer_size <= start_index || stream.remaining == 0 { return Ok(Slot::int(0)); }
    // Behind the last one of the previous batch.
    if last_batch_count.as_int() > 0 { stream.remaining -= 1; }
    Ok(Slot::int(self.fill_in_frames(stream, mode.as_int(), buffer_size, start_index, frames)? as i32))
  }

  /// How many of the youngest frames are of StackWalker, AbstractStackWalker and its subclasses.
  fn frames_of_the_walker(&mut self) -> Result<usize> {
    let loader = vm_mut!(self, class_loader);
    let mut count = 0;
    for frame in self.vframes() {
      let class = frame.class_name();
      const ABSTRACT: &str = "java/lang/StackStreamFactory$AbstractStackWalker";
      if class != "java/lang/StackWalker" && class != ABSTRACT && loader.get(class)?.get_parent_name() != ABSTRACT { break; }
      count += 1;
    }
    Ok(count)
  }

  /// StackWalk::fill_in_frames: how many there were. The stream stays at the last one if
  /// the buffer is full.
  fn fill_in_frames(&mut self, stream: &mut FrameStream, mode: i32, buffer_size: usize, start_index: usize, frames: ju4) -> Result<usize> {
    let mut found: Vec<(*const MethodInfo, usize, Option<LiveFrame>)> = vec![];
    // SAFETY: nothing here runs Java code, so the thread's activations stay as they are.
    let vframes = unsafe { &*(self as *const Self) }.vframes();
    for frame in vframes.skip(self.vframes().count() - stream.remaining) {
      let (method, bci) = self.method_and_bci(&frame);
      // SAFETY: methods stay as long as the VM.
      if let Some(m) = unsafe { method.as_ref() }.filter(|m| !m.is_hidden() || mode & SHOW_HIDDEN_FRAMES != 0 || crate::runtime::arguments::flags().ShowHiddenFrames) {
        let live = (mode & FILL_LIVE_STACK_FRAMES != 0).then(|| LiveFrame {
          mode: if matches!(frame, VFrame::Interpreted(_)) { MODE_INTERPRETED } else { MODE_COMPILED },
          values: frame.values(self),
          monitors: self.monitors_of(&frame, m, start_of_instruction(m, bci)).into_iter().filter(|&monitor| monitor != 0).collect(),
        });
        found.push((m, bci, live));
        if start_index + found.len() >= buffer_size { break; }
      }
      stream.remaining -= 1;
    }
    // Allocation in a native doesn't collect, so the objects stay where they are.
    for (i, &(method, bci, ref live)) in found.iter().enumerate() {
      let frame = vm!(self, heap).get_array_view(frames)?.get(start_index + i)?.as_ref();
      // SAFETY: as above.
      self.fill_frame(frame, unsafe { &*method }, bci, mode & CLASS_INFO_ONLY == 0)?;
      if let Some(live) = live { self.fill_live_frame(frame, live)?; }
    }
    Ok(found.len())
  }

  /// LiveFrameStream::fill_live_stackframe
  fn fill_live_frame(&mut self, frame: ju4, live: &LiveFrame) -> Result<()> {
    let monitors: Vec<_> = live.monitors.iter().map(|&monitor| StackValue::Object(monitor)).collect();
    for (field, values) in [("locals", &live.values.locals), ("operands", &live.values.operands), ("monitors", &monitors)] {
      if values.is_empty() { continue; }
      let objects = values.iter().map(|&value| self.stack_value_object(value)).collect::<Result<Vec<_>>>()?;
      let array = vm!(self, heap).alloc_array("java/lang/Object", objects, values.len())?;
      vm!(self, heap).get_obj_view(frame)?.put_field(field, Slot::obj_ref(array))?;
    }
    vm!(self, heap).get_obj_view(frame)?.put_field("mode", Slot::int(live.mode))
  }

  /// LiveFrameStream::create_primitive_slot_instance. LiveStackFrameInfo.asPrimitive only makes the object, too.
  fn stack_value_object(&mut self, value: StackValue) -> Result<Slot> {
    let bits = match value {
      StackValue::Object(object) => return Ok(Slot::obj_ref(object)),
      StackValue::Bits(bits) => bits,
      StackValue::Dead => 0,
    };
    let slot = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), PRIMITIVE_SLOT)?;
    vm!(self, heap).get_obj_view(slot)?.put_field("value", Slot::long(bits as i64))?;
    Ok(Slot::obj_ref(slot))
  }

  /// java_lang_ClassFrameInfo::init_class, or java_lang_StackFrameInfo::set_method_and_bci.
  fn fill_frame(&mut self, frame: ju4, method: &MethodInfo, bci: usize, need_method_info: bool) -> Result<()> {
    // SAFETY: the holder outlives its method.
    let mirror = self.mirror_of(unsafe { &*method.holder() })?;
    let what = if need_method_info { self.new_resolved_method_name(method, mirror)? } else { mirror };
    let frame = vm!(self, heap).get_obj_view(frame)?;
    frame.put_field("classOrMemberName", Slot::obj_ref(what))?;
    // Those of the StackWalker are there since the object was made.
    let flags = frame.get_field("flags")?.as_int() | member_flags(method);
    frame.put_field("flags", Slot::int(flags))?;
    if need_method_info { frame.put_field("bci", Slot::int(start_of_instruction(method, bci) as i32))?; }
    Ok(())
  }

  /// java_lang_invoke_ResolvedMethodName::find_resolved_method, without its table.
  fn new_resolved_method_name(&mut self, method: &MethodInfo, mirror: ju4) -> Result<ju4> {
    let name = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/invoke/ResolvedMethodName")?;
    let object = vm!(self, heap).get_obj_view(name)?;
    object.put_field("vmholder", Slot::obj_ref(mirror))?;
    object.put_field("vmtarget", Slot::long(&raw const *method as i64))?;
    Ok(name)
  }

  /// java_lang_StackFrameInfo::get_method
  fn method_of_frame_info(&self, frame: ju4) -> Result<&'static MethodInfo> {
    let name = vm!(self, heap).get_obj_view(frame)?.get_field("classOrMemberName")?.as_ref();
    let method = vm!(self, heap).get_obj_view(name)?.get_field("vmtarget")?.as_long();
    // SAFETY: from `new_resolved_method_name`. Methods stay as long as the VM.
    Ok(unsafe { &*(method as *const MethodInfo) })
  }

  /// StackFrameInfo.expandStackFrameInfo(): JVM_ExpandStackFrameInfo.
  pub(crate) fn nat_expand_stack_frame_info(&mut self, args: &NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<Slot> {
    let frame = args.recv().as_ref();
    let method = self.method_of_frame_info(frame)?;
    for (field, value) in [("name", method.get_name()), ("type", method.get_descriptor())] {
      if !vm!(self, heap).get_obj_view(frame)?.get_field(field)?.is_null() { continue; }
      let value = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), value)?;
      vm!(self, heap).get_obj_view(frame)?.put_field(field, Slot::obj_ref(value))?;
    }
    Ok(Slot::NONE)
  }

  /// StackTraceElement.initStackTraceElement(element, frame): JVM_InitStackTraceElement.
  pub(crate) fn nat_init_stack_trace_element(&mut self, args: &NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<Slot> {
    let (element, frame) = (self.non_null_ref(args.params[0].as_ref())?, self.non_null_ref(args.params[1].as_ref())?);
    let method = self.method_of_frame_info(frame)?;
    let bci = vm!(self, heap).get_obj_view(frame)?.get_field("bci")?.as_int();
    self.fill_in_stack_trace_element(element, method, bci as usize)?;
    Ok(Slot::NONE)
  }
}

/// An interpreted frame knows only some byte of the instruction in progress.
fn start_of_instruction(method: &MethodInfo, bci: usize) -> usize {
  let Some(code) = method.get_code().map(|c| c.get_code_vec()) else { return bci };
  let mut start = 0;
  loop {
    let next = start + instruction_length_at(code, start).max(1) as usize;
    if next > bci { return start; }
    start = next;
  }
}

/// get_flags in javaClasses.cpp
fn member_flags(method: &MethodInfo) -> i32 {
  let is_initializer = matches!(method.get_name(), "<init>" | "<clinit>");
  method.get_access_flags() as i32 & RECOGNIZED_METHOD_MODIFIERS
    | if is_initializer { MN_IS_CONSTRUCTOR } else { MN_IS_METHOD }
    | if method.is_caller_sensitive() { MN_CALLER_SENSITIVE } else { 0 }
    | if method.is_hidden() { MN_HIDDEN_MEMBER } else { 0 }
}
