use std::fmt;
use std::sync::Arc;

use color_eyre::eyre::{eyre, Result};


use crate::{runtime::*, utils::*};

use crate::class_loader::class_file::ClassFile;

/// Process-global, insert-only pool of frame metadata strings (class /
/// method-name / signature for synthetic frames with no MethodInfo). Returns
/// a `*const str` valid for the VM lifetime — the pool never evicts, so the
/// pointer stays valid, letting `Frame` store it and remain `Copy` (needed
/// for the arena-embedded header, FLAT_FRAME_PHASE4_PLAN). Dedup'd by value,
/// so it's bounded by the number of distinct synthetic (class,name,type)
/// triples (LambdaForm/Holder methods), not per-call.
pub(crate) fn pool_str(s: &str) -> *const str {
  use std::sync::{Mutex, OnceLock};
  use std::collections::HashSet;
  static POOL: OnceLock<Mutex<HashSet<Box<str>>>> = OnceLock::new();
  let pool = POOL.get_or_init(|| Mutex::new(HashSet::new()));
  let mut g = pool.lock().unwrap();
  if let Some(existing) = g.get(s) {
    return &**existing as *const str;
  }
  let boxed: Box<str> = Box::from(s);
  let ptr = &*boxed as *const str;
  g.insert(boxed);
  ptr
}

#[derive(Debug, Clone, Copy)]
pub struct Frame {
  pub(crate) pc: usize,
  pub(crate) last_opcode_pc: usize,
  /// The "Method*" — a stable `*const MethodInfo` (address-stable Methods
  /// table). Class/method-name/signature are reached THROUGH it lazily on
  /// cold paths (stack traces, debugger), never on the hot execution path
  /// (which uses class_ptr/code_ptr). Replaces the 3 cloned Arc<str> fields. Null for synthetic/LambdaForm frames that
  /// have no MethodInfo; those use `name_fallback`.
  method: *const crate::class_loader::methods::MethodInfo,
  /// Cold-path (class, method_name, method_type) for frames with no
  /// `MethodInfo` (synthetic/LambdaForm/Holder via legacy `new`). Stored as
  /// raw `*const str` into the process-global frame-name pool (`pool_str`,
  /// insert-only, VM-lifetime) so `Frame` is `Copy` — required for the
  /// arena-embedded header (Step 4). `None` for the hot `new_with_method`
  /// path. See FLAT_FRAME_PHASE4_PLAN Step 1.
  name_fallback: Option<[*const str; 3]>,
  // Raw pointer to the bytecodes. The Arc is NOT held here — the bytecode
  // lives in the `Code` attribute inside the Box-pinned ClassFile (and for
  // hidden classes, the loader's classes Vec never frees a ClassFile), which
  // outlives every frame. Callers pass the code Arc to `build` only so it can
  // read `.as_ptr()/.len()`; the Arc they hold (CachedMethodCode / the
  // ClassFile) keeps the bytes alive. See FLAT_FRAME_PHASE4_PLAN Step 1.
  pub(crate) code_ptr: *const u8,
  pub(crate) code_len: usize,
  // Arena-based storage: indices into JVM.arena.buf
  pub(crate) local_start: usize,
  pub(crate) local_len: usize,
  pub(crate) stack_start: usize,
  pub(crate) stack_top: usize, // next free slot (stack_start + current depth)
  pub(crate) stack_end: usize, // exclusive upper bound
  // Direct pointer to ClassFile for O(1) CP access (stable because ClassBox never moves)
  pub(crate) class_ptr: *const ClassFile,
  /// Object ref of the monitor implicitly acquired on entry to a synchronized
  /// method (ACC_SYNCHRONIZED). 0 = method is not synchronized. Released by
  /// pop_frame on every exit path, matching JVMS §2.11.10.
  pub(crate) sync_obj_ref: ju4,
}

impl fmt::Display for Frame {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    writeln!(f, "{}.{} {}", self.get_classname(), self.get_method_name(), self.get_method_type())
  }
}

impl PartialEq for Frame {
  fn eq(&self, other: &Self) -> bool {
    self.get_classname() == other.get_classname() && self.get_method_name() == other.get_method_name()
  }
}

impl Frame {
  /// Legacy constructor: takes class/name/type as Arcs. Used by synthetic /
  /// LambdaForm / MH-adapter push sites that have no `MethodInfo`. The class
  /// Arc becomes `name_fallback`; func_name/func_type are dropped (the cold
  /// accessors derive them — for a method-less frame, method_name/type return
  /// "" which only affects diagnostic output for these synthetic frames).
  ///
  /// Real-method push sites use `new_with_method` to store the Method* and
  /// avoid all three Arc clones.
  pub fn new(
    class: Arc<str>,
    func_name: Arc<str>,
    func_type: Arc<str>,
    code: Arc<Vec<ju1>>,
    local_start: usize,
    local_len: usize,
    stack_start: usize,
    stack_end: usize,
    class_ptr: *const ClassFile,
  ) -> Frame {
    // Intern the 3 names into the VM-lifetime frame-name pool and keep raw
    // pointers — so Frame stays Copy (arena-storable). Dedup'd by triple, so
    // this is bounded by distinct synthetic (class,name,type)s, not per-call.
    let nf = Some([pool_str(&class), pool_str(&func_name), pool_str(&func_type)]);
    Frame::build(std::ptr::null(), nf,
      code.as_ptr(), code.len(), local_start, local_len, stack_start, stack_end, class_ptr)
  }

  /// Synthetic-frame constructor for callers that already hold VM-lifetime
  /// stable `Arc<str>` names (e.g. a `CachedMethodCode` cached in a ClassFile's
  /// `resolved_*` slot — AtomicOption is first-write-wins, never freed/replaced
  /// until the Box-pinned ClassFile drops at VM teardown). Stores `*const str`
  /// derived straight from those Arcs, bypassing `pool_str`'s global mutex +
  /// HashSet dedup entirely.
  ///
  /// SAFETY CONTRACT: the three `Arc<str>` MUST outlive every Frame built from
  /// them. Callers guarantee this by passing names owned by a VM-lifetime
  /// structure (the resolved-method cache). For temporary/owned Arcs with no
  /// such guarantee, use `new` (which interns into the VM-lifetime pool).
  ///
  /// This is the synthetic-frame analogue of `new_with_method`: HotSpot's
  /// method-less frames reference Symbol* that live in the VM symbol table for
  /// the process lifetime; our stable Arcs play the same role, so no per-push
  /// interning/lock is needed.
  #[inline]
  pub fn new_synthetic_stable(
    class: &Arc<str>,
    func_name: &Arc<str>,
    func_type: &Arc<str>,
    code_ptr: *const u8,
    code_len: usize,
    local_start: usize,
    local_len: usize,
    stack_start: usize,
    stack_end: usize,
    class_ptr: *const ClassFile,
  ) -> Frame {
    let nf = Some([
      Arc::as_ptr(class),
      Arc::as_ptr(func_name),
      Arc::as_ptr(func_type),
    ]);
    Frame::build(std::ptr::null(), nf, code_ptr, code_len,
      local_start, local_len, stack_start, stack_end, class_ptr)
  }

  /// Like `new_synthetic_stable`, but takes the three names as raw `*const str`
  /// the caller guarantees are VM-lifetime stable — typically `&str` borrowed
  /// from a pinned `MethodInfo` (`method.get_name()`/`get_descriptor()`, which
  /// live in the Box-pinned ClassFile) and a holder's `get_name_arc()`. Lets
  /// the MH/expanding push paths avoid the per-call `intern()` (a DashMap
  /// get+insert) they previously did ONLY to manufacture a stable `Arc<str>`
  /// for the frame's name fields. See MH_INTERP_PERF_PLAN Lever 1.
  ///
  /// SAFETY CONTRACT: identical to `new_synthetic_stable` — the pointed-to
  /// strings MUST outlive every Frame built from them. A `&str` from a pinned
  /// MethodInfo or a ClassFile name satisfies this (VM lifetime).
  #[inline]
  pub fn new_synthetic_stable_ptr(
    class: *const str,
    func_name: *const str,
    func_type: *const str,
    code_ptr: *const u8,
    code_len: usize,
    local_start: usize,
    local_len: usize,
    stack_start: usize,
    stack_end: usize,
    class_ptr: *const ClassFile,
  ) -> Frame {
    let nf = Some([class, func_name, func_type]);
    Frame::build(std::ptr::null(), nf, code_ptr, code_len,
      local_start, local_len, stack_start, stack_end, class_ptr)
  }

  /// Primary constructor: store the `*const MethodInfo` ("Method*"). No Arc
  /// clones — class/method-name/signature are reached through the pointer on
  /// cold paths. `class_ptr` is the holder (hot CP access).
  /// `code_ptr`/`code_len` point into the Box-pinned ClassFile's Code bytes
  /// (stable; the caller's CachedMethodCode/ClassFile keeps them alive). No
  /// Arc is taken — so the hot push does NOT do a per-call Arc inc/dec.
  #[inline]
  pub fn new_with_method(
    method: *const crate::class_loader::methods::MethodInfo,
    code_ptr: *const u8,
    code_len: usize,
    local_start: usize,
    local_len: usize,
    stack_start: usize,
    stack_end: usize,
    class_ptr: *const ClassFile,
  ) -> Frame {
    Frame::build(method, None, code_ptr, code_len, local_start, local_len, stack_start, stack_end, class_ptr)
  }

  #[inline]
  fn build(
    method: *const crate::class_loader::methods::MethodInfo,
    name_fallback: Option<[*const str; 3]>,
    code_ptr: *const u8,
    code_len: usize,
    local_start: usize,
    local_len: usize,
    stack_start: usize,
    stack_end: usize,
    class_ptr: *const ClassFile,
  ) -> Frame {
    Frame {
      pc: 0,
      last_opcode_pc: 0,
      method,
      name_fallback,
      code_ptr,
      code_len,
      local_start,
      local_len,
      stack_start,
      stack_top: stack_start,
      stack_end,
      class_ptr,
      sync_obj_ref: 0,
    }
  }


  pub fn read_current_opcode(&mut self) -> Result<ju1> {
    self.last_opcode_pc = self.pc;
    self.read_ju1()
  }

  #[cfg(test)]
  pub fn _set_last_opcode_pc(&mut self, pc: usize) {
    self.last_opcode_pc = pc;
  }

  #[inline(always)]
  pub fn read_ju1(&mut self) -> Result<ju1> {
    // Read through the cached code_ptr (raw, into the Box-pinned ClassFile's
    // Code bytes — stable for the frame's life). No Arc deref.
    let op = unsafe { *self.code_ptr.add(self.pc) };
    self.pc += 1;
    Ok(op)
  }

  #[inline(always)]
  pub fn read_ju2(&mut self) -> Result<ju2> {
    let index = unsafe {
      ((*self.code_ptr.add(self.pc) as u16) << 8) | (*self.code_ptr.add(self.pc + 1) as u16)
    };
    self.pc += 2;
    Ok(index)
  }

  #[inline(always)]
  pub fn read_branch_offset(&mut self) -> i32 {
    let raw = unsafe {
      ((*self.code_ptr.add(self.pc) as u16) << 8) | (*self.code_ptr.add(self.pc + 1) as u16)
    };
    self.pc += 2;
    raw as i16 as i32
  }

  pub fn read_ju4(&mut self) -> Result<ju4> {
    let index = unsafe {
      ((*self.code_ptr.add(self.pc) as u32) << 24)
        | ((*self.code_ptr.add(self.pc + 1) as u32) << 16)
        | ((*self.code_ptr.add(self.pc + 2) as u32) << 8)
        | (*self.code_ptr.add(self.pc + 3) as u32)
    };
    self.pc += 4;
    Ok(index as ju4)
  }

  // --- Arena-based local access ---

  #[inline(always)]
  pub fn set_local(&self, buf: &mut [types::Slot], index: usize, value: types::Slot) {
    unsafe { *buf.get_unchecked_mut(self.local_start + index) = value; }
  }

  #[inline(always)]
  pub fn get_local(&self, buf: &[types::Slot], index: usize) -> Result<types::Slot> {
    if index >= self.local_len {
      return Err(eyre!("locals is not big enough {:?} >= {:?}", index, self.local_len));
    }
    Ok(unsafe { *buf.get_unchecked(self.local_start + index) })
  }

  #[inline(always)]
  pub fn get_local_val(&self, buf: &[types::Slot], index: usize) -> types::Slot {
    unsafe { *buf.get_unchecked(self.local_start + index) }
  }

  pub fn get_locals_slice<'a>(&self, buf: &'a [types::Slot]) -> &'a [types::Slot] {
    &buf[self.local_start..self.local_start + self.local_len]
  }

  // --- Arena-based stack access ---

  #[inline(always)]
  pub fn push_stack(&mut self, buf: &mut [types::Slot], value: types::Slot) {
    debug_assert!(self.stack_top < self.stack_end,
      "stack overflow in {}.{}{}: stack_top={} stack_end={}",
      self.get_classname(), self.get_method_name(), self.get_method_type(), self.stack_top, self.stack_end);
    unsafe { *buf.get_unchecked_mut(self.stack_top) = value; }
    self.stack_top += 1;
  }

  #[inline(always)]
  pub fn pop_stack(&mut self, buf: &[types::Slot]) -> Result<types::Slot> {
    if self.stack_top <= self.stack_start {
      return Err(eyre!("stack is empty"));
    }
    self.stack_top -= 1;
    Ok(unsafe { *buf.get_unchecked(self.stack_top) })
  }

  #[inline(always)]
  pub fn pop_stack_unchecked(&mut self, buf: &[types::Slot]) -> types::Slot {
    self.stack_top -= 1;
    unsafe { *buf.get_unchecked(self.stack_top) }
  }

  #[inline(always)]
  pub fn stack_len(&self) -> usize {
    self.stack_top - self.stack_start
  }

  #[inline(always)]
  pub fn stack_peek(&self, buf: &[types::Slot]) -> Option<types::Slot> {
    if self.stack_top > self.stack_start {
      Some(unsafe { *buf.get_unchecked(self.stack_top - 1) })
    } else {
      None
    }
  }

  #[inline(always)]
  pub fn stack_get(&self, buf: &[types::Slot], index_from_bottom: usize) -> types::Slot {
    unsafe { *buf.get_unchecked(self.stack_start + index_from_bottom) }
  }

  pub fn get_stack_slice<'a>(&self, buf: &'a [types::Slot]) -> &'a [types::Slot] {
    &buf[self.stack_start..self.stack_top]
  }

  pub fn set_stack_from_slice(&mut self, buf: &mut [types::Slot], src: &[types::Slot]) {
    for (i, v) in src.iter().enumerate() {
      unsafe { *buf.get_unchecked_mut(self.stack_start + i) = *v; }
    }
    self.stack_top = self.stack_start + src.len();
  }

  // --- Other accessors ---

  /// InterpreterMacroAssembler::narrow: the result of an ireturn, as narrow as the
  /// method declares. The verifier takes any int for a boolean, byte, char or short.
  #[inline(always)]
  pub(crate) fn narrow(&self, result: i32) -> i32 {
    use crate::class_loader::methods::MethodInfo;
    let result_type = match unsafe { self.method.as_ref() } {
      Some(method) => method.result_type(),
      None => MethodInfo::result_type_of(self.get_method_type()),
    };
    match result_type {
      b'I' => result,
      b'Z' => result & 1,
      b'B' => result as i8 as i32,
      b'C' => result as u16 as i32,
      b'S' => result as i16 as i32,
      _ => result,
    }
  }

  /// Stable `*const MethodInfo` for this frame (null for synthetic/LambdaForm
  /// frames that have no MethodInfo). Used by the GC oop-map cross-check to find
  /// the method whose bytecode to analyze for precise roots.
  pub fn method_ptr(&self) -> *const crate::class_loader::methods::MethodInfo {
    self.method
  }

  /// Stable `*const ClassFile` (the holder) for this frame.
  pub fn class_file_ptr(&self) -> *const ClassFile {
    self.class_ptr
  }

  pub fn get_method_name(&self) -> &str {
    if !self.method.is_null() { unsafe { &*self.method }.get_name() }
    else if let Some(nf) = self.name_fallback { unsafe { &*nf[1] } } else { "" }
  }

  pub fn get_method_type(&self) -> &str {
    if !self.method.is_null() { unsafe { &*self.method }.get_descriptor() }
    else if let Some(nf) = self.name_fallback { unsafe { &*nf[2] } } else { "" }
  }

  pub fn get_code_length(&self) -> usize {
    self.code_len
  }

  pub fn get_pc(&self) -> usize {
    self.pc
  }

  pub fn can_jump_by(&self, offset: i32) -> bool {
    (self.last_opcode_pc as i32 + offset) < self.get_code_length() as i32
  }

  pub fn jump_by(&mut self, offset: i32) {
    self.pc = (self.last_opcode_pc as i32 + offset) as usize;
  }

  pub fn jump_to(&mut self, pc: usize) {
    self.pc = pc;
  }

  pub fn get_classname(&self) -> &str {
    // class_ptr (the holder) is authoritative when present; else the method's
    // holder; else the synthetic-frame name_fallback.
    if !self.class_ptr.is_null() {
      unsafe { &*self.class_ptr }.get_name()
    } else if !self.method.is_null() {
      let h = unsafe { &*self.method }.holder();
      if !h.is_null() { unsafe { &*h }.get_name() } else { "" }
    } else if let Some(nf) = self.name_fallback {
      unsafe { &*nf[0] }
    } else {
      ""
    }
  }
}

/// The per-thread call stack of interpreter frames.
///
/// Step 0 of FLAT_FRAME_PHASE4_PLAN: a transparent facade over `Vec<Frame>`.
/// Its entire purpose is to be the single point through which all ~226
/// `self.frames.…` access sites go, so later steps can swap the storage
/// (arena-embedded headers) WITHOUT touching those call sites. Today every
/// method delegates 1:1 to the inner Vec — zero behavior change.
#[derive(Debug, Clone, Default)]
pub struct FrameStack {
    inner: Vec<Frame>,
}

/// Maximum interpreter frame depth — the `frames` Vec is pre-reserved to this
/// at construction and NEVER reallocates past it (a push beyond is a
/// StackOverflowError, checked by callers against MAX_FRAME_DEPTH in
/// frames.rs). Pre-reserving makes `*mut Frame` pointers into the Vec stable
/// for the dispatch loop's lifetime — the prerequisite for the resident
/// dispatch loop retargeting `cur: *mut Frame` across calls
/// (DISPATCH_RESIDENT_PLAN Step 1). Mirrors HotSpot's fixed per-thread Java
/// stack (ThreadStackSize), which likewise never grows once created.
///
/// Sized above the StackOverflowError bound (MAX_FRAME_DEPTH = 4096, checked
/// as `len > 4096`, so the deepest legal push leaves len == 4097) plus
/// headroom, so even a maximal stack never reallocates.
pub const FRAME_STACK_CAPACITY: usize = 4160 + UNPACKED_FRAMES;
/// For the frames that a deoptimized one becomes: they always have room.
pub(crate) const UNPACKED_FRAMES: usize = 256;

impl FrameStack {
    #[inline(always)]
    pub fn with_capacity(_n: usize) -> Self {
        // Always reserve the full frame-stack capacity regardless of the hint:
        // the Vec must never reallocate (see FRAME_STACK_CAPACITY) so raw
        // *mut Frame pointers into it stay valid across pushes.
        FrameStack { inner: Vec::with_capacity(FRAME_STACK_CAPACITY) }
    }

    /// True iff a push would force a reallocation (i.e. we've hit capacity).
    /// Used by debug asserts to prove the no-realloc invariant holds.
    #[inline(always)]
    pub fn at_capacity(&self) -> bool { self.inner.len() >= self.inner.capacity() }

    #[inline(always)]
    pub fn last(&self) -> Option<&Frame> { self.inner.last() }

    #[inline(always)]
    pub fn last_mut(&mut self) -> Option<&mut Frame> { self.inner.last_mut() }

    #[inline(always)]
    pub fn len(&self) -> usize { self.inner.len() }

    #[inline(always)]
    pub fn is_empty(&self) -> bool { self.inner.is_empty() }

    #[inline(always)]
    pub fn push(&mut self, frame: Frame) {
        // The Vec must never reallocate (raw *mut Frame stability — see
        // FRAME_STACK_CAPACITY). A push at capacity would realloc and move the
        // buffer. In practice callers cap depth at MAX_FRAME_DEPTH
        // (== FRAME_STACK_CAPACITY) and throw StackOverflowError first, so this
        // should never fire; the assert proves it in debug builds.
        debug_assert!(!self.at_capacity(),
            "FrameStack realloc would invalidate frame pointers (len={} cap={})",
            self.inner.len(), self.inner.capacity());
        self.inner.push(frame);
    }

    #[inline(always)]
    pub fn pop(&mut self) -> Option<Frame> { self.inner.pop() }

    /// Push into the pre-reserved capacity with no grow path.
    /// SAFETY: the caller has checked `len() <= MAX_FRAME_DEPTH`, which is
    /// below FRAME_STACK_CAPACITY, so the slot is within capacity.
    #[inline(always)]
    pub unsafe fn push_reserved(&mut self, frame: Frame) {
        debug_assert!(!self.at_capacity());
        let n = self.inner.len();
        unsafe {
            self.inner.as_mut_ptr().add(n).write(frame);
            self.inner.set_len(n + 1);
        }
    }

    /// `push_reserved` given the current top frame: the new one is the next
    /// in the buffer. Returns it.
    /// SAFETY: as `push_reserved`, and `top` is the last frame.
    #[inline(always)]
    pub unsafe fn push_above(&mut self, top: *mut Frame, frame: Frame) -> *mut Frame {
        debug_assert!(!self.at_capacity());
        unsafe {
            debug_assert!(std::ptr::eq(top, self.inner.last().unwrap()));
            let new = top.add(1);
            new.write(frame);
            self.inner.set_len(self.inner.len() + 1);
            new
        }
    }

    /// Remove the top frame without moving it out (a frame is plain data:
    /// popping is just a stack-pointer move, as in HotSpot's remove_activation).
    #[inline(always)]
    pub fn pop_discard(&mut self) {
        const _: () = assert!(!std::mem::needs_drop::<Frame>());
        let n = self.inner.len();
        if n > 0 {
            // SAFETY: Frame has no drop glue (asserted above); n-1 <= len.
            unsafe { self.inner.set_len(n - 1) };
        }
    }

    #[inline(always)]
    pub fn get(&self, i: usize) -> Option<&Frame> { self.inner.get(i) }

    #[inline(always)]
    pub fn iter(&self) -> std::slice::Iter<'_, Frame> { self.inner.iter() }
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Frame> { self.inner.iter_mut() }
}

impl std::ops::Index<usize> for FrameStack {
    type Output = Frame;
    #[inline(always)]
    fn index(&self, i: usize) -> &Frame { &self.inner[i] }
}

impl<'a> IntoIterator for &'a FrameStack {
    type Item = &'a Frame;
    type IntoIter = std::slice::Iter<'a, Frame>;
    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter { self.inner.iter() }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::runtime::types::Slot;

  // NOTE: Frame no longer holds the code Arc (only code_ptr) — in production
  // the bytecode is kept alive by the Box-pinned ClassFile. Tests must keep
  // the code Arc alive themselves, so make_frame returns it; dropping it would
  // dangle code_ptr. We leak it here for test simplicity (test process is
  // short-lived).
  fn make_frame(locals: usize, stack: usize) -> (Frame, Vec<Slot>) {
    let total = locals + stack;
    let buf = vec![Slot::NONE; total];
    let code: Arc<Vec<ju1>> = Arc::new(vec![0x00, 0xb1]);
    // Keep the code alive for the whole test run so code_ptr stays valid.
    let code_static: &'static Arc<Vec<ju1>> = Box::leak(Box::new(code));
    let frame = Frame::new(
      Arc::from("TestClass"),
      Arc::from("testMethod"),
      Arc::from("()V"),
      code_static.clone(),
      0,
      locals,
      locals,
      total,
      std::ptr::null(),
    );
    (frame, buf)
  }

  #[test]
  fn test_frame_push_pop_stack() {
    let (mut frame, mut buf) = make_frame(4, 8);
    frame.push_stack(&mut buf, Slot::int(42));
    frame.push_stack(&mut buf, Slot::int(99));
    assert_eq!(frame.stack_len(), 2);
    let val = frame.pop_stack(&buf).unwrap();
    assert_eq!(val, Slot::int(99));
    let val = frame.pop_stack(&buf).unwrap();
    assert_eq!(val, Slot::int(42));
    assert_eq!(frame.stack_len(), 0);
  }

  #[test]
  fn test_frame_set_get_local() {
    let (frame, mut buf) = make_frame(4, 8);
    frame.set_local(&mut buf, 0, Slot::obj_ref(10));
    frame.set_local(&mut buf, 2, Slot::long(999));
    assert_eq!(frame.get_local(&buf, 0).unwrap(), Slot::obj_ref(10));
    assert_eq!(frame.get_local(&buf, 2).unwrap(), Slot::long(999));
  }

  #[test]
  fn test_frame_class_ptr_null() {
    let (frame, _) = make_frame(4, 8);
    assert!(frame.class_ptr.is_null());
  }

  #[test]
  fn test_frame_read_bytecode() {
    let (mut frame, _) = make_frame(4, 8);
    let op = frame.read_ju1().unwrap();
    assert_eq!(op, 0x00);
    assert_eq!(frame.get_pc(), 1);
    let op2 = frame.read_ju1().unwrap();
    assert_eq!(op2, 0xb1);
    assert_eq!(frame.get_pc(), 2);
  }

  #[test]
  fn test_frame_pop_empty_stack_errors() {
    let (mut frame, buf) = make_frame(4, 8);
    assert!(frame.pop_stack(&buf).is_err());
  }

  #[test]
  fn test_frame_metadata() {
    let (frame, _) = make_frame(4, 8);
    assert_eq!(frame.get_classname(), "TestClass");
    assert_eq!(frame.get_method_name(), "testMethod");
    assert_eq!(frame.get_method_type(), "()V");
  }
}
