use std::sync::Arc;
use crate::{class_loader::constant_pool::*, utils::*};
use color_eyre::eyre::{eyre, Result};


#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ConstantValue {
  constantvalue_index: ju2,
}

impl ConstantValue {
  fn parse(bytes: &[u8]) -> Result<(ConstantValue, usize)> {
    let constantvalue_index = ju2_from_bytes(&bytes[0..2])?;

    Ok((
      ConstantValue {
        constantvalue_index,
      },
      2,
    ))
  }

  pub(crate) fn index(&self) -> ju2 {
    self.constantvalue_index
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SourceFile {
  sourcefile_index: ju2,
}

impl SourceFile {
  fn parse(bytes: &[u8]) -> Result<(SourceFile, usize)> {
    let sourcefile_index = ju2_from_bytes(&bytes[0..2])?;

    Ok((SourceFile { sourcefile_index }, 2))
  }

  pub fn sourcefile_index(&self) -> ju2 {
    self.sourcefile_index
  }
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct ExceptionTableEntry {
  start_pc: ju2,
  end_pc: ju2,
  handler_pc: ju2,
  catch_type: String,
  /// The class `catch_type` resolves to (HotSpot ConstantPool::klass_at), once
  /// resolved. ClassFiles are pinned for the VM's lifetime.
  catch_klass: std::sync::atomic::AtomicPtr<crate::class_loader::class_file::ClassFile>,
}

impl Clone for ExceptionTableEntry {
  fn clone(&self) -> Self {
    ExceptionTableEntry {
      catch_type: self.catch_type.clone(),
      catch_klass: std::sync::atomic::AtomicPtr::new(self.catch_klass.load(std::sync::atomic::Ordering::Acquire)),
      ..*self
    }
  }
}

impl ExceptionTableEntry {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(ExceptionTableEntry, usize)> {
    let start_pc = ju2_from_bytes(&bytes[0..2])?;

    let end_pc = ju2_from_bytes(&bytes[2..4])?;

    let handler_pc = ju2_from_bytes(&bytes[4..6])?;

    let catch_type_index = ju2_from_bytes(&bytes[6..8])?;
    let catch_type = if catch_type_index == 0 {
      "finally".to_string()
    } else {
      cp.resolve_class_name(catch_type_index)?
    };

    Ok((
      ExceptionTableEntry {
        start_pc,
        end_pc,
        handler_pc,
        catch_type,
        catch_klass: Default::default(),
      },
      8,
    ))
  }

  /// `start_pc <= bci < end_pc` (JVMS §4.7.3: end_pc is exclusive, so a rethrow
  /// from a handler at `end_pc` doesn't reach that handler again).
  fn covers(&self, bci: ju2) -> bool {
    self.start_pc <= bci && bci < self.end_pc
  }

  /// The resolved catch type; `resolve` loads the class the first time.
  fn catch_klass(&self, resolve: &mut dyn FnMut(&str) -> Result<*const crate::class_loader::class_file::ClassFile>) -> Result<&crate::class_loader::class_file::ClassFile> {
    use std::sync::atomic::Ordering;
    let mut k = self.catch_klass.load(Ordering::Acquire) as *const crate::class_loader::class_file::ClassFile;
    if k.is_null() {
      k = resolve(&self.catch_type)?;
      self.catch_klass.store(k as *mut _, Ordering::Release);
    }
    // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
    Ok(unsafe { &*k })
  }

  pub(crate) fn get_handler_pc(&self) -> ju2 {
    self.handler_pc
  }
  pub(crate) fn get_start_pc(&self) -> ju2 {
    self.start_pc
  }
  pub(crate) fn get_end_pc(&self) -> ju2 {
    self.end_pc
  }
  /// True ONLY for a JVMS `catch_type == 0` handler (finally / synthetic
  /// any-handler). HotSpot's `do_exception_edge` stops scanning further handlers
  /// for a bci only at such a catch-all. A `catch (Throwable)` is a TYPED handler
  /// (catch_type != 0) and does NOT stop the scan — later handlers in the table
  /// (e.g. a finally that also guards the catch block) still get exception edges.
  /// Treating Throwable as a catch-all made the oop-map analyzer skip those later
  /// handler blocks → it deemed them unreachable → missed roots (found by the
  /// StackMapTable verifier: ScopedValueContainer.doRun etc.). The parser stores
  /// catch_type_index==0 as the string "finally"; match exactly that.
  pub(crate) fn is_catch_all(&self) -> bool {
    self.catch_type == "finally"
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Code {
  max_stack: ju2,
  max_locals: ju2,
  code_length: ju4,
  code: Arc<Vec<ju1>>,
  exception_table: Vec<ExceptionTableEntry>,
  attributes: Attributes,
}

/// Per-slot type classification for the oop-map verifier: is a local/stack slot
/// a REFERENCE, a primitive/top, or the high half of a category-2 value. Derived
/// from the class file's StackMapTable (the JVM verifier's authoritative record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind {
  /// Reference (Object/Uninitialized/UninitializedThis/Null) — a GC root.
  Ref,
  /// Primitive value (Integer/Float) or `top` (undefined). Not a root.
  Prim,
  /// The SECOND (high) slot of a Long/Double — occupies a slot but is not a root
  /// and is never the low slot the oop map would index.
  Cat2Hi,
}

/// One StackMapTable frame, resolved to an absolute bci with per-slot kinds.
#[derive(Debug, Clone)]
pub struct StackMapFrameResolved {
  pub bci: usize,
  /// Local slots (index = JVM local slot number; Long/Double occupy two).
  pub locals: Vec<SlotKind>,
  /// Operand stack slots, bottom-first.
  pub stack: Vec<SlotKind>,
}

impl Code {
  /// Resolve the StackMapTable into absolute-bci frames with per-slot ref/prim
  /// classification (the JVM verifier's ground truth). Returns None if the method
  /// has no StackMapTable (e.g. no branches → the implicit entry frame only, which
  /// callers can derive from the descriptor). This encapsulates the frame-type
  /// delta/chop/append/full accumulation so the oop-map verifier can diff our
  /// GenerateOopMap against it. 1:1 with JVMS §4.7.4 frame semantics.
  pub fn stackmap_frames(&self, is_static: bool, descriptor: &str) -> Option<Vec<StackMapFrameResolved>> {
    let table = self.attributes.attributes.iter().find_map(|a| match &a.info {
      AttributeInfoInfoEnum::StackMapTable(t) => Some(t),
      _ => None,
    })?.entries().ok()?;
    // The StackMapTable's frames are deltas from the IMPLICIT entry frame (bci 0,
    // not stored): `this` (ref, if instance) + each parameter (long/double take
    // two slots). Without seeding this, every local index in an append/chop frame
    // is shifted and the ref/prim classification is garbage. 1:1 JVMS §4.10.1.6.
    let entry_locals: Vec<SlotKind> = {
      let mut v = Vec::new();
      if !is_static { v.push(SlotKind::Ref); } // `this`
      let b = descriptor.as_bytes();
      let mut i = 1; // skip '('
      while i < b.len() && b[i] != b')' {
        match b[i] {
          b'L' => { while i < b.len() && b[i] != b';' { i += 1; } i += 1; v.push(SlotKind::Ref); }
          b'[' => {
            while i < b.len() && b[i] == b'[' { i += 1; }
            if i < b.len() && b[i] == b'L' { while i < b.len() && b[i] != b';' { i += 1; } }
            i += 1; v.push(SlotKind::Ref);
          }
          b'J' | b'D' => { v.push(SlotKind::Prim); v.push(SlotKind::Cat2Hi); i += 1; }
          _ => { v.push(SlotKind::Prim); i += 1; }
        }
      }
      v
    };
    // Map a verification_type_info to (SlotKind, occupies_two_slots).
    fn kind_of(v: &VerificationTypeInfo) -> (SlotKind, bool) {
      match v.info {
        VerificationTypeInfoEnum::Long | VerificationTypeInfoEnum::Double =>
          (SlotKind::Prim, true), // low slot is Prim; a Cat2Hi is appended
        VerificationTypeInfoEnum::Integer | VerificationTypeInfoEnum::Float
        | VerificationTypeInfoEnum::Top => (SlotKind::Prim, false),
        VerificationTypeInfoEnum::Null | VerificationTypeInfoEnum::UninitializedThis
        | VerificationTypeInfoEnum::Object { .. }
        | VerificationTypeInfoEnum::Uninitialized { .. } => (SlotKind::Ref, false),
      }
    }
    // Expand a verification_type_info list into flat per-slot kinds (Long/Double
    // contribute [Prim, Cat2Hi]).
    fn expand(list: &[VerificationTypeInfo]) -> Vec<SlotKind> {
      let mut out = Vec::with_capacity(list.len());
      for v in list {
        let (k, two) = kind_of(v);
        out.push(k);
        if two { out.push(SlotKind::Cat2Hi); }
      }
      out
    }
    let mut frames = Vec::with_capacity(table.len());
    // The StackMapTable's first frame is relative to bci 0 (delta = offset);
    // subsequent frames are relative to (prev_bci + 1). `locals` carries across
    // append/chop/same; `stack` is per-frame.
    let mut locals: Vec<SlotKind> = entry_locals;
    let mut bci: isize = -1;
    for f in &table {
      let (delta, stack, new_locals): (u16, Vec<SlotKind>, Option<Vec<SlotKind>>) =
        match &f.frame_enum {
          StackMapFrameEnum::SameFrame => (f.frame_type as u16, vec![], None),
          StackMapFrameEnum::SameLocals1StackItemFrame { stack } =>
            ((f.frame_type - 64) as u16, expand(stack), None),
          StackMapFrameEnum::SameLocals1StackItemFrameExtended { offset_delta, stack } =>
            (*offset_delta, expand(stack), None),
          StackMapFrameEnum::ChopFrame { offset_delta } => {
            let k = (251 - f.frame_type) as usize; // chop k locals (by verification entries)
            // Chop removes k *locals entries*; but our `locals` is flat (Cat2Hi
            // expanded). Remove k entries from the tail, skipping Cat2Hi halves.
            let mut removed = 0;
            while removed < k {
              match locals.pop() {
                Some(SlotKind::Cat2Hi) => { locals.pop(); removed += 1; } // pop hi+lo = 1 entry
                Some(_) => { removed += 1; }
                None => break,
              }
            }
            (*offset_delta, vec![], None)
          }
          StackMapFrameEnum::SameFrameExtended { offset_delta } => (*offset_delta, vec![], None),
          StackMapFrameEnum::AppendFrame { offset_delta, locals: appended } => {
            let mut nl = locals.clone();
            nl.extend(expand(appended));
            (*offset_delta, vec![], Some(nl))
          }
          StackMapFrameEnum::FullFrame { offset_delta, locals: fl, stack: fs, .. } =>
            (*offset_delta, expand(fs), Some(expand(fl))),
        };
      if let Some(nl) = new_locals { locals = nl; }
      bci = if bci < 0 { delta as isize } else { bci + delta as isize + 1 };
      frames.push(StackMapFrameResolved { bci: bci as usize, locals: locals.clone(), stack });
    }
    Some(frames)
  }

  /// Create a Code attribute from raw bytecodes.
  pub fn synthetic(max_stack: ju2, max_locals: ju2, bytecode: Vec<u8>) -> Self {
    let code_length = bytecode.len() as ju4;
    Code {
      max_stack,
      max_locals,
      code_length,
      code: Arc::new(bytecode),
      exception_table: vec![],
      attributes: Attributes::new(vec![]),
    }
  }

  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(Code, usize)> {
    let max_stack = ju2_from_bytes(&bytes[0..2])?;

    let max_locals = ju2_from_bytes(&bytes[2..4])?;

    let code_length = ju4_from_bytes(&bytes[4..8])?;

    let mut index = 8;

    let code_slice = &bytes[index..];

    let code = get_slice_arr(code_slice, 0, code_length as usize).to_vec();

    index += code_length as usize;

    let exception_table_length = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let mut exception_table: Vec<ExceptionTableEntry> = vec![];

    for _ in 0..(exception_table_length as usize) {
      let slice = &bytes[index..];

      let (excep, bytes_read) = ExceptionTableEntry::parse(slice, cp)?;

      index += bytes_read;

      exception_table.push(excep);
    }

    let (attributes, attributes_size) = Attributes::parse(&bytes[index..], cp, Place::Code)?;

    index += attributes_size;

    Ok((
      Code {
        max_stack,
        max_locals,
        code_length,
        code: Arc::new(code),
        exception_table,
        attributes,
      },
      index,
    ))
  }

  pub(crate) fn get_max_locals(&self) -> ju2 {
    self.max_locals
  }

  pub(crate) fn get_max_stack(&self) -> ju2 {
    self.max_stack
  }

  /// Handler PCs of every exception-table entry (basic-block starts for the
  /// GC oop-map abstract interpreter). Duplicates are harmless (marking a BB
  /// header twice is idempotent).
  pub(crate) fn handler_pcs(&self) -> Vec<usize> {
    self.exception_table.iter().map(|e| e.get_handler_pc() as usize).collect()
  }

  /// Full exception-table try-ranges as `(start_pc, end_pc, handler_pc,
  /// is_catch_all)` — for the GC oop-map abstract interpreter's exception-edge
  /// merge (`do_exception_edge`): every trappable bytecode in `[start,end)` must
  /// merge its live locals into `handler_pc`'s block, or a local stored inside a
  /// try-block is dropped from the handler's (and downstream) oop map. In
  /// exception-table order (HotSpot scans it in order and stops at a catch-all).
  pub(crate) fn exception_ranges(&self) -> Vec<(usize, usize, usize, bool)> {
    self.exception_table.iter().map(|e| (
      e.get_start_pc() as usize,
      e.get_end_pc() as usize,
      e.get_handler_pc() as usize,
      e.is_catch_all(),
    )).collect()
  }
  /// The name of the class that each entry of `exception_ranges` catches; None for all.
  #[cfg(jit)]
  pub(crate) fn catch_types(&self) -> impl Iterator<Item = Option<&str>> {
    self.exception_table.iter().map(|e| (!e.is_catch_all()).then_some(&*e.catch_type))
  }

  pub(crate) fn _get_attribute(&self, index: usize) -> &AttributeInfo {
    self.attributes.get(index)
  }

  /// Before the class is there for anybody.
  pub(crate) fn code_mut(&mut self) -> &mut Vec<ju1> { Arc::get_mut(&mut self.code).expect("code that nobody runs yet") }
  pub(crate) fn get_code_vec(&self) -> &Arc<Vec<ju1>> {
    &self.code
  }

  /// Look up the source line number for a given bytecode PC.
  pub(crate) fn get_line_number(&self, pc: ju2) -> Option<ju2> {
    let mut best_pc = 0;
    let mut best_line = None;
    for attr in &self.attributes.attributes {
      if let AttributeInfoInfoEnum::LineNumberTable(lnt) = &attr.info {
        for entry in &lnt.line_number_table {
          if entry.start_pc() <= pc && entry.start_pc() >= best_pc {
            best_pc = entry.start_pc();
            best_line = Some(entry.line_number());
          }
        }
      }
    }
    best_line
  }

  /// The index of the name that the local variable `slot` has at `bci`.
  pub(crate) fn local_variable_name(&self, bci: usize, slot: usize) -> Option<ju2> {
    let tables = self.attributes.attributes.iter().filter_map(|attribute| match &attribute.info {
      AttributeInfoInfoEnum::LocalVariableTable(table) => Some(table),
      _ => None,
    });
    tables.flatten().find(|variable| {
      let start = usize::from(variable.start);
      (start..start + usize::from(variable.length)).contains(&bci) && usize::from(variable.slot) == slot
    }).map(|variable| variable.name_index)
  }

  /// HotSpot Method::fast_exception_handler_bci_for: the handler for an
  /// exception of class `ex_klass` (supers built) thrown at `bci`. If resolving
  /// a catch type fails, the error comes with that entry's handler bci.
  pub(crate) fn exception_handler_for(
    &self,
    resolve: &mut dyn FnMut(&str) -> Result<*const crate::class_loader::class_file::ClassFile>,
    bci: ju2,
    ex_klass: &crate::class_loader::class_file::ClassFile,
  ) -> std::result::Result<Option<ju2>, (ju2, color_eyre::Report)> {
    for entry in self.exception_table.iter().filter(|e| e.covers(bci)) {
      if entry.is_catch_all() { return Ok(Some(entry.handler_pc)); }
      let k = entry.catch_klass(resolve).map_err(|e| (entry.handler_pc, e))?;
      // Every superclass of a class with built supers has them built too.
      if k.super_depth_if_built().is_some_and(|d| ex_klass.is_subtype_of(k, d)) {
        return Ok(Some(entry.handler_pc));
      }
    }
    Ok(None)
  }

  /// Prepend bytecode to this Code attribute (used by JFR class transformer to
  /// inject `ldc_w <ThisClass>; invokestatic FlightRecorder.register; nop nop`
  /// into Event-subclass `<clinit>` methods, matching HotSpot's
  /// JfrEventClassTransformer::insert_clinit_method).
  ///
  /// Shifts `exception_table` PCs by `prefix.len()`, shifts LineNumberTable
  /// `start_pc`s by the same amount, drops StackMapTable (we don't run a
  /// verifier), and grows `max_stack` to at least `min_max_stack`.
  pub(crate) fn prepend_code(&mut self, prefix: &[ju1], min_max_stack: ju2) {
    let shift = prefix.len() as ju2;
    let mut new_code: Vec<ju1> = Vec::with_capacity(prefix.len() + self.code.len());
    new_code.extend_from_slice(prefix);
    new_code.extend_from_slice(&self.code);
    self.code = Arc::new(new_code);
    self.code_length = self.code.len() as ju4;
    if self.max_stack < min_max_stack {
      self.max_stack = min_max_stack;
    }
    for e in self.exception_table.iter_mut() {
      e.start_pc += shift;
      e.end_pc += shift;
      e.handler_pc += shift;
    }
    for attr in self.attributes.attributes.iter_mut() {
      match &mut attr.info {
        AttributeInfoInfoEnum::LineNumberTable(lnt) => {
          for entry in lnt.line_number_table.iter_mut() {
            entry.start_pc += shift;
          }
        }
        AttributeInfoInfoEnum::StackMapTable(_) => {
          // Mark for removal — handled below.
        }
        _ => {}
      }
    }
    // Drop StackMapTable entirely (we don't run the verifier, and
    // recomputing frames after a prepend is non-trivial).
    self.attributes.attributes = std::mem::take(&mut self.attributes.attributes).into_vec().into_iter()
      .filter(|a| !matches!(a.info, AttributeInfoInfoEnum::StackMapTable(_))).collect();
  }
}

/// Where a local variable has a name: an entry of a LocalVariableTable.
#[derive(Debug, Clone)]
pub struct LocalVariable {
  start: ju2,
  length: ju2,
  name_index: ju2,
  slot: ju2,
}

impl LocalVariable {
  /// The entries: each is start, length, name, descriptor and slot.
  fn parse_table(bytes: &[u8]) -> Result<Box<[LocalVariable]>> {
    let (entries, _) = bytes.get(2..).unwrap_or_default().as_chunks::<10>();
    entries.iter().map(|entry| {
      let field = |i: usize| ju2_from_bytes(&entry[2 * i..2 * i + 2]);
      Ok(LocalVariable { start: field(0)?, length: field(1)?, name_index: field(2)?, slot: field(4)? })
    }).collect()
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LineNumberTableEntry {
  start_pc: ju2,
  line_number: ju2,
}

impl LineNumberTableEntry {
  pub fn start_pc(&self) -> ju2 {
    self.start_pc
  }
  pub fn line_number(&self) -> ju2 {
    self.line_number
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.12
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LineNumberTable {
  line_number_table: Box<[LineNumberTableEntry]>,
}

impl LineNumberTable {
  fn parse(bytes: &[u8]) -> Result<(LineNumberTable, usize)> {
    let line_number_table_length = ju2_from_bytes(&bytes[0..2])?;

    let mut line_number_table: Vec<LineNumberTableEntry> = Vec::with_capacity(line_number_table_length as usize);

    let mut index = 2;

    for _ in 0..line_number_table_length {
      let slice = &bytes[index..];

      let start_pc = ju2_from_bytes(&slice[0..2])?;

      let line_number = ju2_from_bytes(&slice[2..4])?;

      index += 4;

      line_number_table.push(LineNumberTableEntry {
        start_pc,
        line_number,
      });
    }

    Ok((
      LineNumberTable {
        line_number_table: line_number_table.into(),
      },
      index,
    ))
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.28
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub struct NestHost {
  host_class_index: ju2,
}

impl NestHost {
  fn parse(bytes: &[u8]) -> Result<(NestHost, usize)> {
    let host_class_index = ju2_from_bytes(&bytes[0..2])?;

    Ok((NestHost { host_class_index }, 2))
  }

  pub(crate) fn get_host_class_index(&self) -> ju2 {
    self.host_class_index
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.29
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct NestMembers {
  number_of_classes: ju2,
  classes: Vec<ju2>,
}

impl NestMembers {
  fn parse(bytes: &[u8]) -> Result<(NestMembers, usize)> {
    let number_of_classes = ju2_from_bytes(&bytes[0..2])?;

    let mut classes: Vec<ju2> = vec![];

    let mut index = 2;

    for _ in 0..number_of_classes {
      let slice = &bytes[index..];

      let class = ju2_from_bytes(&slice[0..2])?;

      classes.push(class);

      index += 2;
    }

    Ok((
      NestMembers {
        number_of_classes,
        classes,
      },
      index,
    ))
  }

  /// CONSTANT_Class_info indices of the nest members (JVMS §4.7.29).
  pub(crate) fn get_classes(&self) -> &[ju2] {
    &self.classes
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct InnerClassesClass {
  inner_class_info_index: ju2,
  outer_class_info_index: ju2,
  inner_name: String,
  inner_class_name: String,
  outer_class_name: String,
  inner_class_access_flags: ju2,
}

impl InnerClassesClass {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(InnerClassesClass, usize)> {
    let inner_class_info_index = ju2_from_bytes(&bytes[0..2])?;

    let outer_class_info_index = ju2_from_bytes(&bytes[2..4])?;

    let inner_name_index = ju2_from_bytes(&bytes[4..6])?;
    let inner_name = if inner_name_index == 0 {
      "".to_string()
    } else {
      cp.resolve_name(inner_name_index)?
    };

    let inner_class_name = if inner_class_info_index == 0 {
      "".to_string()
    } else {
      cp.resolve_class_name(inner_class_info_index).unwrap_or_default()
    };

    let outer_class_name = if outer_class_info_index == 0 {
      "".to_string()
    } else {
      cp.resolve_class_name(outer_class_info_index).unwrap_or_default()
    };

    let inner_class_access_flags = ju2_from_bytes(&bytes[6..8])?;

    Ok((
      InnerClassesClass {
        inner_class_info_index,
        outer_class_info_index,
        inner_name,
        inner_class_name,
        outer_class_name,
        inner_class_access_flags,
      },
      8,
    ))
  }

  pub(crate) fn get_name(&self) -> &str {
    &self.inner_name
  }

  /// The index and the name of the constant.
  pub(crate) fn inner_class(&self) -> (ju2, &str) { (self.inner_class_info_index, &self.inner_class_name) }

  pub(crate) fn outer_class(&self) -> (ju2, &str) { (self.outer_class_info_index, &self.outer_class_name) }

  pub(crate) fn get_inner_class_name(&self) -> &str {
    &self.inner_class_name
  }

  pub(crate) fn get_outer_class_name(&self) -> &str {
    &self.outer_class_name
  }

  pub(crate) fn get_inner_class_info_name(&self) -> &str {
    &self.inner_class_name
  }

  pub(crate) fn get_inner_class_access_flags(&self) -> ju2 {
    self.inner_class_access_flags
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.6
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct InnerClasses {
  number_of_classes: ju2,
  classes: Vec<InnerClassesClass>,
}

impl InnerClasses {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(InnerClasses, usize)> {
    let number_of_classes = ju2_from_bytes(&bytes[0..2])?;

    let mut classes: Vec<InnerClassesClass> = vec![];

    let mut index = 2;

    for _ in 0..number_of_classes {
      let slice = &bytes[index..];

      let (class, bytes_read) = InnerClassesClass::parse(slice, cp)?;

      classes.push(class);

      index += bytes_read;
    }

    Ok((
      InnerClasses {
        number_of_classes,
        classes,
      },
      index,
    ))
  }

  pub(crate) fn get_inner_classes(&self) -> &Vec<InnerClassesClass> {
    &self.classes
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.9
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Signature {
  signature_index: ju2,
}

impl Signature {
  fn parse(bytes: &[u8]) -> Result<(Signature, usize)> {
    let signature_index = ju2_from_bytes(&bytes[0..2])?;

    Ok((Signature { signature_index }, 2))
  }

  pub fn get_signature_index(&self) -> ju2 {
    self.signature_index
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.5
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Exceptions {
  exception_index_table: Box<[ju2]>,
}

impl Exceptions {
  fn parse(bytes: &[u8]) -> Result<(Exceptions, usize)> {
    let number_of_exceptions = ju2_from_bytes(&bytes[0..2])?;

    let mut exception_index_table: Vec<ju2> = vec![];

    let mut index = 2;

    for _ in 0..number_of_exceptions {
      let slice = &bytes[index..];

      let excep = ju2_from_bytes(&slice[0..2])?;

      exception_index_table.push(excep);

      index += 2;
    }

    Ok((
      Exceptions {
        exception_index_table: exception_index_table.into(),
      },
      index,
    ))
  }

  pub(crate) fn get_exception_index_table(&self) -> &[ju2] {
    &self.exception_index_table
  }
}

/// The types of the annotations (JVMS 4.7.16), which are what matters to the VM. Those after a damaged
/// one are missing, as in ClassFileParser's parse_annotations: Java code complains about them.
#[derive(Debug, Clone)]
pub struct RuntimeVisibleAnnotations {
  types: Box<[Arc<str>]>,
}

impl RuntimeVisibleAnnotations {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Self {
    let mut types = vec![];
    let mut rest = bytes;
    for _ in 0..take_u2(&mut rest).unwrap_or(0) {
      let Some(name) = rest.first_chunk().and_then(|index| cp.name_at(ju2::from_be_bytes(*index)).ok()) else { break };
      types.push(super::symbols::intern(name));
      if skip_annotation(&mut rest).is_none() { break; }
    }
    RuntimeVisibleAnnotations { types: types.into() }
  }

  pub(crate) fn has_polymorphic_signature(&self) -> bool { self.has_annotation("Ljava/lang/invoke/MethodHandle$PolymorphicSignature;") }

  pub(crate) fn has_annotation(&self, descriptor: &str) -> bool { self.types.iter().any(|ty| **ty == *descriptor) }
}

fn take_u2(bytes: &mut &[u8]) -> Option<ju2> { bytes.split_off(..2).map(|b| ju2::from_be_bytes([b[0], b[1]])) }

/// None: the bytes end before the annotation does, or have an unknown tag.
fn skip_annotation(bytes: &mut &[u8]) -> Option<()> {
  let _type = take_u2(bytes)?;
  for _ in 0..take_u2(bytes)? {
    let _member = take_u2(bytes)?;
    skip_annotation_value(bytes)?;
  }
  Some(())
}

fn skip_annotation_value(bytes: &mut &[u8]) -> Option<()> {
  match *bytes.split_off_first()? {
    b'B' | b'C' | b'I' | b'S' | b'Z' | b'D' | b'F' | b'J' | b'c' | b's' => bytes.split_off(..2).map(|_| ()),
    b'e' => bytes.split_off(..4).map(|_| ()),
    b'[' => (0..take_u2(bytes)?).try_for_each(|_| skip_annotation_value(bytes)),
    b'@' => skip_annotation(bytes),
    _ => None,
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum VerificationTypeInfoEnum {
  Top,
  Integer,
  Float,
  Long,
  Double,
  Null,
  UninitializedThis,
  Object { cpool_index: ju2 },
  Uninitialized { offset: ju2 },
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct VerificationTypeInfo {
  tag: ju1,
  info: VerificationTypeInfoEnum,
}

impl VerificationTypeInfo {
  fn parse(bytes: &[u8]) -> Result<(VerificationTypeInfo, usize)> {
    let tag = bytes[0];

    let (info, bytes_read) = match tag {
      0 => (VerificationTypeInfoEnum::Top, 0),
      1 => (VerificationTypeInfoEnum::Integer, 0),
      2 => (VerificationTypeInfoEnum::Float, 0),
      3 => (VerificationTypeInfoEnum::Double, 0),
      4 => (VerificationTypeInfoEnum::Long, 0),
      5 => (VerificationTypeInfoEnum::Null, 0),
      6 => (VerificationTypeInfoEnum::UninitializedThis, 0),
      7 => {
        let cpool_index = ju2_from_bytes(&bytes[1..3])?;

        (VerificationTypeInfoEnum::Object { cpool_index }, 2)
      }
      8 => {
        let offset = ju2_from_bytes(&bytes[1..3])?;

        (VerificationTypeInfoEnum::Uninitialized { offset }, 2)
      }
      _ => return Err(eyre!("verification type info not recognized: {:?}", tag)),
    };

    Ok((
      VerificationTypeInfo { tag, info },
      (bytes_read + 1) as usize,
    ))
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum StackMapFrameEnum {
  SameFrame, /* 0-63 */
  SameLocals1StackItemFrame {
    /* 64-127 */ stack: Vec<VerificationTypeInfo>,
  },
  SameLocals1StackItemFrameExtended {
    /* 247 */ offset_delta: ju2,
    stack: Vec<VerificationTypeInfo>,
  },
  ChopFrame {
    /* 248-250 */ offset_delta: ju2,
  },
  SameFrameExtended {
    /* 251 */ offset_delta: ju2,
  },
  AppendFrame {
    /* 252-254 */ offset_delta: ju2,
    locals: Vec<VerificationTypeInfo>,
  },
  FullFrame {
    /* 255 */
    offset_delta: ju2,
    number_of_locals: ju2,
    locals: Vec<VerificationTypeInfo>,
    number_of_stack_items: ju2,
    stack: Vec<VerificationTypeInfo>,
  },
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct StackMapFrame {
  frame_type: ju1,
  frame_enum: StackMapFrameEnum,
}

impl StackMapFrame {
  fn parse(bytes: &[u8]) -> Result<(StackMapFrame, usize)> {
    let frame_type = bytes[0];

    let (frame_enum, bytes_read) = match frame_type {
      0..=63 => (StackMapFrameEnum::SameFrame, 0),
      64..=127 => {
        let mut stack: Vec<VerificationTypeInfo> = vec![];

        let (verinfo, bytes_read) = VerificationTypeInfo::parse(&bytes[1..])?;

        stack.push(verinfo);

        (
          StackMapFrameEnum::SameLocals1StackItemFrame { stack },
          bytes_read,
        )
      }
      247 => {
        let offset_delta = ju2_from_bytes(&bytes[1..3])?;

        let mut stack: Vec<VerificationTypeInfo> = vec![];

        let (verinfo, bytes_read) = VerificationTypeInfo::parse(&bytes[3..])?;

        stack.push(verinfo);

        (
          StackMapFrameEnum::SameLocals1StackItemFrameExtended {
            offset_delta,
            stack,
          },
          bytes_read + 2, // parsing verification info + offset_delta
        )
      }
      248..=250 => {
        let offset_delta = ju2_from_bytes(&bytes[1..3])?;

        (StackMapFrameEnum::ChopFrame { offset_delta }, 2)
      }
      251 => {
        let offset_delta = ju2_from_bytes(&bytes[1..3])?;

        (StackMapFrameEnum::SameFrameExtended { offset_delta }, 2)
      }
      252..=254 => {
        let offset_delta = ju2_from_bytes(&bytes[1..3])?;

        let mut locals: Vec<VerificationTypeInfo> = vec![];

        let num_locals = frame_type - 251;

        let mut index = 3;

        for _ in 0..num_locals {
          let (verinfo, bytes_read) = VerificationTypeInfo::parse(&bytes[index..])?;

          index += bytes_read;

          locals.push(verinfo);
        }

        (
          StackMapFrameEnum::AppendFrame {
            offset_delta,
            locals,
          },
          index - 1, // not include the frame_type
        )
      }
      255 => {
        let offset_delta = ju2_from_bytes(&bytes[1..3])?;

        let number_of_locals = ju2_from_bytes(&bytes[3..5])?;

        let mut locals: Vec<VerificationTypeInfo> = vec![];

        let mut index = 5;

        for _ in 0..number_of_locals {
          let (verinfo, bytes_read) = VerificationTypeInfo::parse(&bytes[index..])?;

          index += bytes_read;

          locals.push(verinfo);
        }

        let number_of_stack_items = ju2_from_bytes(&bytes[index..index + 2])?;

        let mut stack: Vec<VerificationTypeInfo> = vec![];

        index += 2;

        for _ in 0..number_of_stack_items {
          let (verinfo, bytes_read) = VerificationTypeInfo::parse(&bytes[index..])?;

          index += bytes_read;

          stack.push(verinfo);
        }

        (
          StackMapFrameEnum::FullFrame {
            offset_delta,
            number_of_locals,
            locals,
            number_of_stack_items,
            stack,
          },
          index - 1, // not include the frame_type
        )
      }
      _ => return Err(eyre!("stack map table not recognized: {:?}", frame_type)),
    };

    Ok((
      StackMapFrame {
        frame_type,
        frame_enum,
      },
      bytes_read + 1,
    ))
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.4
/// As in the class file (ConstMethod::stackmap_data): only checks of the oop maps read it.
#[derive(Debug, Clone)]
pub struct StackMapTable(Box<[u8]>);

impl StackMapTable {
  fn entries(&self) -> Result<Vec<StackMapFrame>> {
    let mut index = 2;
    (0..ju2_from_bytes(&self.0[0..2])?).map(|_| {
      let (entry, bytes_read) = StackMapFrame::parse(&self.0[index..])?;
      index += bytes_read;
      Ok(entry)
    }).collect()
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BootstrapMethod {
  bootstrap_method_ref: ju2,
  bootstrap_arguments: Vec<ju2>,
}

impl BootstrapMethod {
  fn parse(bytes: &[u8]) -> Result<(BootstrapMethod, usize)> {
    let bootstrap_method_ref = ju2_from_bytes(&bytes[0..2])?;

    let num_bootstrap_arguments = ju2_from_bytes(&bytes[2..4])?;

    let mut bootstrap_arguments: Vec<ju2> = vec![];

    let mut index = 4;

    for _ in 0..num_bootstrap_arguments {
      let arg = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

      index += 2;

      bootstrap_arguments.push(arg);
    }

    Ok((
      BootstrapMethod {
        bootstrap_method_ref,
        bootstrap_arguments,
      },
      index,
    ))
  }

  pub(crate) fn get_method_ref(&self) -> ju2 {
    self.bootstrap_method_ref
  }

  pub(crate) fn get_arguments(&self) -> &Vec<ju2> {
    &self.bootstrap_arguments
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BootstrapMethods {
  num_bootstrap_methods: ju2,
  bootstrap_methods: Vec<BootstrapMethod>,
}

impl BootstrapMethods {
  fn parse(bytes: &[u8]) -> Result<(BootstrapMethods, usize)> {
    let num_bootstrap_methods = ju2_from_bytes(&bytes[0..2])?;

    let mut bootstrap_methods: Vec<BootstrapMethod> = vec![];

    let mut index = 2;

    for _ in 0..num_bootstrap_methods {
      let (entry, bytes_read) = BootstrapMethod::parse(&bytes[index..])?;

      index += bytes_read;

      bootstrap_methods.push(entry);
    }

    Ok((
      BootstrapMethods {
        num_bootstrap_methods,
        bootstrap_methods,
      },
      index,
    ))
  }

  pub fn get(&self, index: usize) -> &BootstrapMethod {
    &self.bootstrap_methods[index]
  }
}

#[derive(Debug, Clone)]
pub struct MethodParameter {
  name_index: ju2,
  access_flags: ju2,
}

impl MethodParameter {
  /// 0: it has no name.
  pub fn name_index(&self) -> ju2 { self.name_index }
  pub fn access_flags(&self) -> ju2 { self.access_flags }

  fn parse(bytes: &[u8]) -> Result<(MethodParameter, usize)> {
    let name_index = ju2_from_bytes(&bytes[0..2])?;

    let access_flags = ju2_from_bytes(&bytes[2..4])?;

    Ok((
      MethodParameter {
        name_index,
        access_flags,
      },
      4,
    ))
  }
}

#[derive(Debug, Clone)]
pub struct MethodParameters {
  parameters: Box<[MethodParameter]>,
}

impl MethodParameters {
  pub fn parameters(&self) -> &[MethodParameter] { &self.parameters }

  fn parse(bytes: &[u8]) -> Result<(MethodParameters, usize)> {
    let parameters_count = bytes[0];

    let mut parameters: Vec<MethodParameter> = vec![];

    let mut index = 1;

    for _ in 0..parameters_count {
      let (entry, bytes_read) = MethodParameter::parse(&bytes[index..])?;

      index += bytes_read;

      parameters.push(entry);
    }

    Ok((
      MethodParameters { parameters: parameters.into() },
      index,
    ))
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct EnclosingMethod {
  class_name: String,
  method_name: String,
  method_descriptor: String,
}

impl EnclosingMethod {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(EnclosingMethod, usize)> {
    let class_index = ju2_from_bytes(&bytes[0..2])?;
    let class_name = cp.resolve_class_name(class_index)?;

    let method_index = ju2_from_bytes(&bytes[2..4])?;
    // no defined within a method
    let (method_name, method_descriptor) = if method_index == 0 {
      ("".to_string(), "".to_string())
    } else {
      cp.resolve_name_and_type(method_index)?
    };

    Ok((
      EnclosingMethod {
        class_name,
        method_name,
        method_descriptor,
      },
      4,
    ))
  }

  pub(crate) fn get_classname(&self) -> &str {
    &self.class_name
  }

  pub(crate) fn define_in_method(&self) -> bool {
    !self.method_name.is_empty()
  }

  pub(crate) fn get_method_name(&self) -> &str {
    &self.method_name
  }

  pub(crate) fn get_method_descriptor(&self) -> &str {
    &self.method_descriptor
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct PermittedSubclasses {
  number_of_classes: ju2,
  classes: Vec<ju2>,
}

impl PermittedSubclasses {
  fn parse(bytes: &[u8]) -> Result<(PermittedSubclasses, usize)> {
    let number_of_classes = ju2_from_bytes(&bytes[0..2])?;

    let mut classes: Vec<ju2> = vec![];

    let mut index = 2;

    for _ in 0..number_of_classes {
      let slice = &bytes[index..];

      let class = ju2_from_bytes(&slice[0..2])?;

      classes.push(class);

      index += 2;
    }

    Ok((
      PermittedSubclasses {
        number_of_classes,
        classes,
      },
      index,
    ))
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RecordComponent {
  name_index: ju2,
  descriptor_index: ju2,
  attributes: Attributes,
}

impl RecordComponent {
  pub fn get_name_index(&self) -> ju2 { self.name_index }
  pub fn get_descriptor_index(&self) -> ju2 { self.descriptor_index }
  pub(crate) fn attributes(&self) -> &Attributes { &self.attributes }

  pub fn get_signature_index(&self) -> Option<ju2> {
    self.attributes.signature_index()
  }

  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(RecordComponent, usize)> {
    let name_index = ju2_from_bytes(&bytes[0..2])?;

    let descriptor_index = ju2_from_bytes(&bytes[2..4])?;

    let (attributes, attributes_size) = Attributes::parse(&bytes[4..], cp, Place::RecordComponent)?;

    let index = 4 + attributes_size;

    Ok((
      RecordComponent {
        name_index,
        descriptor_index,
        attributes,
      },
      index,
    ))
  }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Record {
  components_count: ju2,
  components: Vec<RecordComponent>,
}

impl Record {
  pub fn get_components(&self) -> &[RecordComponent] { &self.components }

  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(Record, usize)> {
    let components_count = ju2_from_bytes(&bytes[0..2])?;

    let mut components = vec![];

    let mut index = 2;

    for _ in 0..components_count {
      let slice = &bytes[index..];

      let (comp, size) = RecordComponent::parse(slice, cp)?;

      components.push(comp);

      index += size;
    }

    Ok((
      Record {
        components_count,
        components,
      },
      index,
    ))
  }
}

// https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.6
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum AttributeInfoInfoEnum {
  // Critical
  ConstantValue(ConstantValue), /* https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.2 */
  Code(Box<Code>), // https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.3
  StackMapTable(StackMapTable),
  BootstrapMethods(Box<BootstrapMethods>),
  NestHost(NestHost),
  NestMembers(Box<NestMembers>),
  PermittedSubclasses(Box<PermittedSubclasses>),
  // ================================================== //
  // Might be critical
  Exceptions(Exceptions),
  InnerClasses(Box<InnerClasses>),
  EnclosingMethod(Box<EnclosingMethod>),
  Synthetic,
  Signature(Signature),
  Record(Box<Record>),
  SourceFile(SourceFile), /* https://docs.oracle.com/javase/specs/jvms/se23/html/jvms-4.html#jvms-4.7.10 */
  LineNumberTable(LineNumberTable),
  LocalVariableTable(Box<[LocalVariable]>),
  // ================================================== //
  // Not critical
  SourceDebugExtension,
  Deprecated,
  Ignored,
  RuntimeVisibleAnnotations(RuntimeVisibleAnnotations),
  AnnotationDefault,
  MethodParameters(MethodParameters),
  Module,
  ModulePackages,
  ModuleMainClass,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct AttributeInfo {
  info: AttributeInfoInfoEnum,
}
/// A class has many: what is large is elsewhere.
const _: () = assert!(size_of::<AttributeInfo>() <= 24);

impl AttributeInfo {
  /// What it has besides itself.
  fn metadata_size(&self) -> usize {
    use AttributeInfoInfoEnum::*;
    match &self.info {
      Code(code) => size_of_val(&**code) + code.code.len() + size_of_val(&code.exception_table[..]) + code.attributes.metadata_size(),
      StackMapTable(table) => table.0.len(),
      BootstrapMethods(table) => size_of_val(&**table) + size_of_val(&table.bootstrap_methods[..])
        + table.bootstrap_methods.iter().map(|method| size_of_val(&method.bootstrap_arguments[..])).sum::<usize>(),
      NestMembers(members) => size_of_val(&**members) + size_of_val(&members.classes[..]),
      PermittedSubclasses(subclasses) => size_of_val(&**subclasses) + size_of_val(&subclasses.classes[..]),
      Exceptions(exceptions) => size_of_val(&exceptions.exception_index_table[..]),
      InnerClasses(classes) => size_of_val(&**classes) + size_of_val(&classes.classes[..]),
      EnclosingMethod(method) => size_of_val(&**method),
      Record(record) => size_of_val(&**record) + size_of_val(&record.components[..])
        + record.components.iter().map(|component| component.attributes.metadata_size()).sum::<usize>(),
      LineNumberTable(table) => size_of_val(&table.line_number_table[..]),
      LocalVariableTable(table) => size_of_val(&table[..]),
      RuntimeVisibleAnnotations(annotations) => size_of_val(&annotations.types[..]),
      MethodParameters(parameters) => size_of_val(&parameters.parameters[..]),
      ConstantValue(_) | NestHost(_) | Synthetic | Signature(_) | SourceFile(_) | SourceDebugExtension
        | Deprecated | Ignored | AnnotationDefault | Module | ModulePackages | ModuleMainClass => 0,
    }
  }

  fn parse(bytes: &[u8], cp: &ConstantPool, place: Place) -> Result<(AttributeInfo, usize)> {
    let mut index = 0;

    let attribute_name_index: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let attribute_length: ju4 = ju4_from_bytes(get_slice_arr(bytes, index, 4))?;

    index += 4;

    let attribute_name = cp.name_at(attribute_name_index)?;

    let info_slice = &bytes[index..];

    //debug!("{:?}", attribute_name);
    let (info, bytes_read) = match attribute_name {
      _ if !place.has(attribute_name, cp.major_version) => (AttributeInfoInfoEnum::Ignored, attribute_length as usize),
      "Code" => {
        let (code, bytes_read) = Code::parse(info_slice, cp)?;

        (AttributeInfoInfoEnum::Code(Box::new(code)), bytes_read)
      }
      "SourceFile" => {
        let (source_file, bytes_read) = SourceFile::parse(info_slice)?;

        (AttributeInfoInfoEnum::SourceFile(source_file), bytes_read)
      }
      "LineNumberTable" => {
        let (source_file, bytes_read) = LineNumberTable::parse(info_slice)?;

        (
          AttributeInfoInfoEnum::LineNumberTable(source_file),
          bytes_read,
        )
      }
      "LocalVariableTable" => {
        let table = &info_slice[..attribute_length as usize];
        (AttributeInfoInfoEnum::LocalVariableTable(LocalVariable::parse_table(table)?), table.len())
      }
      "NestHost" => {
        let (nest_host, bytes_read) = NestHost::parse(info_slice)?;

        (AttributeInfoInfoEnum::NestHost(nest_host), bytes_read)
      }
      "NestMembers" => {
        let (nest_members, bytes_read) = NestMembers::parse(info_slice)?;

        (AttributeInfoInfoEnum::NestMembers(Box::new(nest_members)), bytes_read)
      }
      "InnerClasses" => {
        let (inner_classes, bytes_read) = InnerClasses::parse(info_slice, cp)?;

        (
          AttributeInfoInfoEnum::InnerClasses(Box::new(inner_classes)),
          bytes_read,
        )
      }
      "Signature" => {
        let (signature, bytes_read) = Signature::parse(info_slice)?;

        (AttributeInfoInfoEnum::Signature(signature), bytes_read)
      }
      "Exceptions" => {
        let (exceptions, bytes_read) = Exceptions::parse(info_slice)?;

        (AttributeInfoInfoEnum::Exceptions(exceptions), bytes_read)
      }
      "RuntimeVisibleAnnotations" => {
        let annotations = &info_slice[..attribute_length as usize];
        (AttributeInfoInfoEnum::RuntimeVisibleAnnotations(RuntimeVisibleAnnotations::parse(annotations, cp)), annotations.len())
      }
      "StackMapTable" => {
        let length = attribute_length as usize;

        (AttributeInfoInfoEnum::StackMapTable(StackMapTable(get_slice_arr(info_slice, 0, length).into())), length)
      }
      "ConstantValue" => {
        let (constant, bytes_read) = ConstantValue::parse(info_slice)?;

        (AttributeInfoInfoEnum::ConstantValue(constant), bytes_read)
      }
      "BootstrapMethods" => {
        let (methods, bytes_read) = BootstrapMethods::parse(info_slice)?;

        (AttributeInfoInfoEnum::BootstrapMethods(Box::new(methods)), bytes_read)
      }
      "MethodParameters" => {
        let (methods, bytes_read) = MethodParameters::parse(info_slice)?;

        (AttributeInfoInfoEnum::MethodParameters(methods), bytes_read)
      }
      "EnclosingMethod" => {
        let (method, bytes_read) = EnclosingMethod::parse(info_slice, cp)?;

        (AttributeInfoInfoEnum::EnclosingMethod(Box::new(method)), bytes_read)
      }
      "PermittedSubclasses" => {
        let (subclasses, bytes_read) = PermittedSubclasses::parse(info_slice)?;

        (
          AttributeInfoInfoEnum::PermittedSubclasses(Box::new(subclasses)),
          bytes_read,
        )
      }
      "Deprecated" => (AttributeInfoInfoEnum::Deprecated, 0),
      "Record" => {
        let (record, bytes_read) = Record::parse(info_slice, cp)?;

        (AttributeInfoInfoEnum::Record(Box::new(record)), bytes_read)
      }
      // Not needed for execution, or not known: those are ignored silently (JVMS 4.7.1).
      _ => (AttributeInfoInfoEnum::Ignored, attribute_length as usize),
    };

    // Only InnerClasses in old class files may have another length than it says.
    debug_assert!(attribute_length as usize == bytes_read || attribute_name == "InnerClasses" && cp.major_version < 49);

    let attr = AttributeInfo {
      info,
    };

    Ok((attr, 2 + 4 + attribute_length as usize))
  }

  pub fn get_info(&self) -> &AttributeInfoInfoEnum {
    &self.info
  }

  pub fn get_info_mut(&mut self) -> &mut AttributeInfoInfoEnum {
    &mut self.info
  }

  /// Create a synthetic Code attribute wrapping pre-built bytecode.
  pub fn synthetic_code(code: Code) -> Self {
    AttributeInfo {
      info: AttributeInfoInfoEnum::Code(Box::new(code)),
    }
  }
}

/// What has the attributes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Place { Class, Field, Method, Code, RecordComponent }

impl Place {
  /// Whether ClassFileParser reads the attribute here, in a class file of this version. It skips others.
  fn has(self, attribute: &str, major_version: ju2) -> bool {
    let (is_here, since) = match attribute {
      "SourceFile" | "InnerClasses" => (self == Place::Class, 0),
      "EnclosingMethod" => (self == Place::Class, 49),
      "BootstrapMethods" => (self == Place::Class, 51),
      "NestHost" | "NestMembers" => (self == Place::Class, 55),
      "Record" => (self == Place::Class, 60),
      "PermittedSubclasses" => (self == Place::Class, 61),
      "ConstantValue" => (self == Place::Field, 0),
      "Code" | "Exceptions" | "MethodParameters" => (self == Place::Method, 0),
      "LineNumberTable" | "LocalVariableTable" => (self == Place::Code, 0),
      "StackMapTable" => (self == Place::Code, 50),
      "RuntimeVisibleParameterAnnotations" | "AnnotationDefault" => (self == Place::Method, 49),
      "Signature" | "RuntimeVisibleAnnotations" | "RuntimeVisibleTypeAnnotations" => (self != Place::Code, 49),
      _ => (true, 0),
    };
    is_here && major_version >= since
  }
}

#[derive(Debug, Clone)]
pub struct Attributes {
  pub(crate) attributes: Box<[AttributeInfo]>,
  /// Few have any.
  raw: Option<Box<RawAnnotations>>,
}

/// As the class file has them.
#[derive(Debug, Clone, Default)]
struct RawAnnotations {
  annotations: Option<Box<[ju1]>>,
  parameter_annotations: Option<Box<[ju1]>>,
  type_annotations: Option<Box<[ju1]>>,
  annotation_default: Option<Box<[ju1]>>,
}

impl RawAnnotations {
  fn metadata_size(&self) -> usize {
    let parts = [&self.annotations, &self.parameter_annotations, &self.type_annotations, &self.annotation_default];
    size_of_val(self) + parts.into_iter().flatten().map(|bytes| bytes.len()).sum::<usize>()
  }
}

impl Attributes {
  pub(crate) fn metadata_size(&self) -> usize {
    size_of_val(&self.attributes[..]) + self.attributes.iter().map(AttributeInfo::metadata_size).sum::<usize>()
      + self.raw.as_ref().map_or(0, |raw| raw.metadata_size())
  }

  pub(crate) fn get_mut(&mut self, index: usize) -> &mut AttributeInfo { &mut self.attributes[index] }

  pub fn new(attributes: Vec<AttributeInfo>) -> Attributes {
    Attributes { attributes: attributes.into(), raw: None }
  }

  pub(crate) fn parse(bytes: &[u8], cp: &ConstantPool, place: Place) -> Result<(Attributes, usize)> {
    let mut attributes: Vec<AttributeInfo> = vec![];
    let mut raw: Option<Box<RawAnnotations>> = None;

    let mut index: usize = 0;

    let attributes_count: ju2 = ju2_from_bytes(&bytes[0..2])?;

    index += 2;

    for _ in 0..attributes_count {
      let slice = &bytes[index..];

      let (attribute, size) = AttributeInfo::parse(slice, cp, place)?;

      let content = || Some(slice[6..size].into());
      match cp.name_at(ju2_from_bytes(&slice[0..2])?)? {
        name if !place.has(name, cp.major_version) => {}
        "RuntimeVisibleAnnotations" => raw.get_or_insert_default().annotations = content(),
        "RuntimeVisibleParameterAnnotations" => raw.get_or_insert_default().parameter_annotations = content(),
        "RuntimeVisibleTypeAnnotations" => raw.get_or_insert_default().type_annotations = content(),
        "AnnotationDefault" => raw.get_or_insert_default().annotation_default = content(),
        _ => {}
      }

      index += size;

      if !matches!(attribute.info, AttributeInfoInfoEnum::Ignored) { attributes.push(attribute); }
    }

    Ok((Attributes { attributes: attributes.into(), raw }, index))
  }

  pub fn empty() -> Attributes { Attributes::new(vec![]) }

  pub(crate) fn raw_annotations(&self) -> Option<&[ju1]> { self.raw.as_ref()?.annotations.as_deref() }
  pub(crate) fn raw_parameter_annotations(&self) -> Option<&[ju1]> { self.raw.as_ref()?.parameter_annotations.as_deref() }
  pub(crate) fn raw_type_annotations(&self) -> Option<&[ju1]> { self.raw.as_ref()?.type_annotations.as_deref() }
  pub(crate) fn raw_annotation_default(&self) -> Option<&[ju1]> { self.raw.as_ref()?.annotation_default.as_deref() }

  /// The constant pool index of the generic signature.
  pub(crate) fn signature_index(&self) -> Option<ju2> {
    self.attributes.iter().find_map(|a| match &a.info {
      AttributeInfoInfoEnum::Signature(signature) => Some(signature.get_signature_index()),
      _ => None,
    })
  }

  pub fn len(&self) -> usize {
    self.attributes.len()
  }

  pub fn get(&self, index: usize) -> &AttributeInfo {
    &self.attributes[index]
  }

  pub fn _get_code(&self) -> Option<&Code> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::Code(c) = attr.get_info() {
        return Some(c);
      }
    }
    None
  }

  pub fn get_enclosing_method(&self) -> Option<&EnclosingMethod> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::EnclosingMethod(c) = attr.get_info() {
        return Some(c);
      }
    }
    None
  }

  pub(crate) fn remove_inner_classes(&mut self) {
    for attribute in &mut self.attributes { if matches!(attribute.info, AttributeInfoInfoEnum::InnerClasses(_)) { attribute.info = AttributeInfoInfoEnum::Ignored; } }
  }

  pub fn get_inner_classes(&self) -> Option<&InnerClasses> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::InnerClasses(c) = attr.get_info() {
        return Some(c);
      }
    }
    None
  }

  pub fn get_record(&self) -> Option<&Record> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::Record(r) = attr.get_info() {
        return Some(r);
      }
    }
    None
  }

  pub fn get_nest_host(&self) -> Option<&NestHost> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::NestHost(c) = attr.get_info() {
        return Some(c);
      }
    }
    None
  }

  pub(crate) fn permitted_subclasses(&self) -> Option<&[ju2]> {
    self.attributes.iter().find_map(|attribute| match attribute.get_info() {
      AttributeInfoInfoEnum::PermittedSubclasses(subclasses) => Some(&subclasses.classes[..]),
      _ => None,
    })
  }

  pub fn get_nest_members(&self) -> Option<&NestMembers> {
    for attr in &self.attributes {
      if let AttributeInfoInfoEnum::NestMembers(c) = attr.get_info() {
        return Some(c);
      }
    }
    None
  }
}
