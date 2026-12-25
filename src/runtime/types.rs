use std::{fmt, sync::Arc};

use super::compressed_oops::NarrowOop;
use color_eyre::eyre::{eyre, Result};
use log::debug;

use crate::{
  class_loader::loader::ClassLoader,
  runtime::*,
  utils::*,
};

/// Untagged JVM slot — 8 bytes, type is implicit from the opcode.
/// Like HotSpot's intptr_t stack slots.
#[derive(Copy, Clone, PartialEq, Eq)]
#[repr(transparent)]
pub struct Slot(pub u64);

impl Slot {
  pub const NONE: Slot = Slot(0);
  pub const NULL: Slot = Slot(0);

  #[inline(always)] pub fn int(v: i32) -> Self { Self(v as u32 as u64) }
  #[inline(always)] pub fn long(v: i64) -> Self { Self(v as u64) }
  #[inline(always)] pub fn float(v: f32) -> Self { Self(v.to_bits() as u64) }
  #[inline(always)] pub fn double(v: f64) -> Self { Self(v.to_bits()) }
  #[inline(always)] pub fn obj_ref(v: u64) -> Self { Self(v) }

  #[inline(always)] pub fn as_int(self) -> i32 { self.0 as i32 }
  #[inline(always)] pub fn as_long(self) -> i64 { self.0 as i64 }
  #[inline(always)] pub fn as_float(self) -> f32 { f32::from_bits(self.0 as u32) }
  #[inline(always)] pub fn as_double(self) -> f64 { f64::from_bits(self.0) }
  #[inline(always)] pub fn as_ref(self) -> u64 { self.0 }
  #[inline(always)] pub fn is_null(self) -> bool { self.0 == 0 }
}

impl std::fmt::Debug for Slot {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "Slot(0x{:x})", self.0)
  }
}

impl std::fmt::Display for Slot {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "Slot(0x{:x})", self.0)
  }
}


/// Zero-cost handle into the arena. No data, no copy — just two indices.
#[derive(Debug, Copy, Clone)]
pub struct StackSlice {
  pub start: usize,
  pub len: usize,
}

impl StackSlice {
  #[inline(always)]
  pub const fn new(start: usize, len: usize) -> Self { Self { start, len } }
}

#[inline(always)]
pub fn is_cat2(desc: &str) -> bool {
  matches!(desc.as_bytes().first(), Some(b'J') | Some(b'D'))
}

/// Whether the class of this name is that of a primitive type.
pub fn is_primitive(classname: &str) -> bool {
  crate::utils::PrimitiveType::from_name(classname).is_some()
}

pub fn check_type(loader: &mut ClassLoader, left: &str, right: &str) -> Result<bool> {
  // Fast identity case (the overwhelmingly common call).
  if left == right {
    return Ok(true);
  }
  check_type_uncached(loader, left, right)
}

fn check_type_uncached(loader: &mut ClassLoader, left: &str, right: &str) -> Result<bool> {
  let left_buf: String;
  let left = if left.starts_with('L') && left.ends_with(';') && !left.starts_with("[") {
    left_buf = left[1..left.len()-1].to_string();
    &left_buf
  } else { left };
  let right_buf: String;
  let right = if right.starts_with('L') && right.ends_with(';') && !right.starts_with("[") {
    right_buf = right[1..right.len()-1].to_string();
    &right_buf
  } else { right };

  if left == right {
    return Ok(true);
  }

  if right == "Null" && !is_primitive(left) {
    return Ok(true);
  }

  if left == "Ljava/lang/Object;" || left == "java/lang/Object" {
    return Ok(true);
  }

  if left.starts_with("[") && right.starts_with("[") {
    // JVMS array subtyping (checkcast/instanceof §6.5): S[] is a subtype of
    // T[] ONLY when S and T are both reference types and S <: T. If EITHER
    // element is a primitive, the arrays are compatible only if the element
    // types are identical (int[] is NOT an Object[] / float[] etc.). The
    // earlier code recursed on the elements unconditionally, so int[] vs
    // Object[] hit the "left == Object -> true" rule at the element level and
    // wrongly reported true. (The element identity case is already handled by
    // the `left == right` check above, so here a primitive element on either
    // side that isn't identical means not-a-subtype.) See
    // openjdk-src objArrayKlass.cpp: a primitive array is a TypeArrayKlass
    // whose only array supertypes are Object/Cloneable/Serializable.
    let le = get_array_element_class_name(left);
    let re = get_array_element_class_name(right);
    if is_primitive(&le) || is_primitive(&re) {
      // Not identical (else `left == right` would have returned true) and at
      // least one side is primitive -> incompatible array types.
      return Ok(false);
    }
    // Both elements are reference types -> covariant: S[] <: T[] iff S <: T.
    return check_type(loader, &le, &re);
  }

  if left.starts_with("[") && !right.starts_with("[") {
    return Ok(false);
  }

  if !left.starts_with("[") && right.starts_with("[") {
    // An array type is assignable to exactly three non-array supertypes
    // (JLS §4.10.3): Object (handled above), Cloneable, and Serializable.
    // Every array implements both interfaces, so e.g. `int[] instanceof
    // Cloneable` is true.
    if left == "java/lang/Cloneable" || left == "Ljava/lang/Cloneable;"
      || left == "java/io/Serializable" || left == "Ljava/io/Serializable;"
    {
      return Ok(true);
    }
    return Ok(false);
  }

  // Fast path: HotSpot's two-tier is_subtype_of over the per-klass
  // primary_supers display + secondary_supers (built at init). Covers both
  // superclass and interface subtyping in one mechanism — no recursive walk,
  // no global lock. Returns None only if a klass isn't loadable/buildable
  // (then fall back to the legacy string walk below for safety).
  if let Some(result) = loader.subtype_check(left, right)? {
    return Ok(result);
  }

  // Fallback (rare): klass not available as a built ClassFile. Use the
  // original recursive walk.
  if is_subtype(loader, left, right)? {
    return Ok(true);
  }
  if implements_interface(loader, left, right)? {
    return Ok(true);
  }

  debug!("Not possible : {:?} = {:?}", left, right);

  Ok(false)
}

pub fn is_subtype(loader: &mut ClassLoader, left: &str, right: &str) -> Result<bool> {
  if left == "java/lang/Object" || left == right {
    return Ok(true);
  }

  let mut parent_class_name = right.to_string();

  while parent_class_name != *"java/lang/Object" {
    let interfaces: Arc<Vec<String>> = loader.get(&parent_class_name)
      .map(|c| c.get_interfaces_arc())
      .unwrap_or_default();
    for iface in interfaces.iter() {
      if iface == left {
        return Ok(true);
      }
      if is_subtype(loader, left, iface)? {
        return Ok(true);
      }
    }

    parent_class_name = {
      let class = loader.get(&parent_class_name)?;
      class.get_parent_name().to_owned()
    };

    if parent_class_name == left {
      return Ok(true);
    }
  }

  Ok(false)
}

pub fn implements_interface(loader: &mut ClassLoader, left: &str, right: &str) -> Result<bool> {
  debug!("Check if {:?} implements {:?}", right, left);
  loader.has_interface(left, right)
}

/// Flat, fixed-size object header — the HotSpot-`oop` analogue (RAW_ARRAY_HEAP_PLAN).
/// One per heap slot, in a parallel mmap table indexed by `obj_ref`, so the hot
/// array opcodes can read `len`/`data_ptr` at fixed offsets WITHOUT dereferencing
/// the fat `Instance` enum + matching its discriminant. `klass` discriminates
/// array-vs-object for the cold paths (the verifier guarantees array ops only see
/// arrays, so the hot path needs no discriminant — matches HotSpot's `iaload`).
///
/// Phase 1 (shadow): written at alloc alongside the `Instance` enum, cross-checked
/// against it; the hot ops migrate to reading it in Steps 4-5.
#[derive(Debug)]
#[repr(C)]
pub struct Oop {
  pub klass: KlassPtr,        // null = sentinel
  /// [lock:2 | age:4 | identity hash:26] — see HASH_MASK / AGE_MASK / LOCK_MASK. Atomic because
  /// other threads CAS the lock bits while it is read (HotSpot's markWord is
  /// likewise only accessed atomically).
  pub hash: std::sync::atomic::AtomicU32,
  /// ARRAY: element count. In an instance the header ends before this word and
  /// its fields begin here (instanceOopDesc::base_offset_in_bytes, 8 with
  /// -XX:+UseCompactObjectHeaders).
  pub len: u32,
}
// An array's elements follow at ElemType::base_offset.

/// instanceOopDesc::base_offset_in_bytes: where an instance's fields begin.
pub const INSTANCE_BASE_OFFSET: usize = std::mem::offset_of!(Oop, len);

/// A by-value snapshot of an object's header (the hash/lock word read once,
/// atomically). What `Heap::oop` returns and the object/array views carry.
#[derive(Debug, Copy, Clone)]
pub struct OopHeader {
  pub klass: KlassPtr,
  pub len: u32,
  /// The hash/lock word as read; see `Oop::HASH_MASK` / `Oop::LOCK_MASK`.
  pub hash: u32,
}
impl OopHeader {
  #[inline(always)]
  pub fn of(oop: &Oop) -> OopHeader { OopHeader { klass: oop.klass, len: oop.len, hash: oop.mark() } }
  #[inline(always)]
  pub fn is_array(&self) -> bool { self.klass.is_array_klass() }
}
unsafe impl Send for Oop {}
unsafe impl Sync for Oop {}
impl Oop {
  #[cfg(test)]
  pub const fn new(klass: KlassPtr, len: u32, mark: u32) -> Oop {
    Oop { klass, len, hash: std::sync::atomic::AtomicU32::new(mark) }
  }

  /// Write the header, without the length that only arrays have.
  /// SAFETY: `oop` addresses unused heap.
  #[inline(always)]
  pub unsafe fn init_header(oop: *mut Oop, klass: KlassPtr) {
    // SAFETY: see above.
    unsafe {
      std::ptr::addr_of_mut!((*oop).klass).write(klass);
      std::ptr::addr_of_mut!((*oop).hash).write(std::sync::atomic::AtomicU32::new(Oop::PROTOTYPE));
    }
  }

  /// Write the header of a new instance of `size` slots and zero its body
  /// (HotSpot MemAllocator: mem_clear, then the header).
  /// SAFETY: `oop` addresses `size` slots of unused heap.
  #[inline(always)]
  pub unsafe fn init_object(oop: *mut Oop, klass: KlassPtr, size: usize) {
    unsafe {
      let base = oop as *mut Slot;
      for i in super::arena::INSTANCE_HEADER_SLOTS..size { *base.add(i) = Slot::NULL; }
      Self::init_header(oop, klass);
    }
  }

  /// The whole header word.
  #[inline(always)]
  pub fn mark(&self) -> u32 { self.hash.load(std::sync::atomic::Ordering::Relaxed) }

  /// oopDesc::age.
  #[inline(always)]
  pub fn age(&self) -> u32 { (self.mark() & Self::AGE_MASK) >> Self::AGE_SHIFT }

  /// oopDesc::incr_age (markWord::incr_age saturates); the new age. Collector
  /// only, with the world stopped.
  #[inline(always)]
  pub fn incr_age(&self) -> u32 {
    let age = (self.age() + 1).min(Self::MAX_AGE);
    self.hash.store((self.mark() & !Self::AGE_MASK) | (age << Self::AGE_SHIFT), std::sync::atomic::Ordering::Relaxed);
    age
  }

  /// The identity hash, made on first use (ObjectSynchronizer::FastHashCode).
  pub fn identity_hash(&self) -> u32 {
    use std::sync::atomic::Ordering::Relaxed;
    let mut mark = self.mark();
    loop {
      if mark & Self::HASH_MASK != 0 { return mark & Self::HASH_MASK; }
      let hash = crate::utils::next_identity_hash();
      match self.hash.compare_exchange(mark, mark | hash, Relaxed, Relaxed) {
        Ok(_) => return hash,
        Err(now) => mark = now,
      }
    }
  }

  // The `hash` word doubles as the lock word, like HotSpot's markWord
  // (markWord.hpp: hash, age and lock bits share the header word). Bits 30-31
  // are the LM_LIGHTWEIGHT lock state, changed by CAS (see
  // runtime/jvm/synchronizer.rs); bits 26-29 the number of young collections
  // survived, changed only by the collector with the world stopped; bits 0-25
  // the identity hash, 0 until it is asked for (HotSpot's 32-bit markWord has 25).
  /// markWord::prototype: the header word of a new object.
  pub const PROTOTYPE: u32 = 0;
  pub const HASH_MASK: u32 = 0x03FF_FFFF;
  pub const AGE_SHIFT: u32 = 26;
  pub const AGE_MASK: u32 = 0x3C00_0000;
  /// markWord::max_age.
  pub const MAX_AGE: u32 = Self::AGE_MASK >> Self::AGE_SHIFT;
  pub const LOCK_MASK: u32 = 0xC000_0000;
  /// markWord::unlocked_value.
  pub const UNLOCKED: u32 = 0;
  /// markWord::locked_value: fast-locked, owner is on its thread's LockStack.
  pub const FAST_LOCKED: u32 = 0x4000_0000;
  /// markWord::monitor_value: inflated, the ObjectMonitor is in the MonitorTable.
  pub const INFLATED: u32 = 0x8000_0000;

  /// The header word holding hash + lock bits of the object at `obj_ref`.
  /// SAFETY of the deref: like `Heap::oop`, the caller passes a published,
  /// non-null obj_ref (the object's header address).
  #[inline(always)]
  pub fn mark_word<'a>(obj_ref: crate::utils::ju4) -> &'a std::sync::atomic::AtomicU32 {
    unsafe { &(*(obj_ref as *const Oop)).hash }
  }

  /// The elements of the array at `obj_ref`, which has this type (arrayOopDesc::base).
  #[inline(always)]
  pub fn elements(obj_ref: crate::utils::ju4, elem: ElemType) -> *mut u8 { (obj_ref as usize + elem.base_offset()) as *mut u8 }
}

/// narrowKlass: a class as in an object's header, its address in the class space
/// (class_loader/class_space.rs).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(transparent)]
pub struct KlassPtr(pub u32);
unsafe impl Send for KlassPtr {}
unsafe impl Sync for KlassPtr {}
impl KlassPtr {
  pub fn null() -> Self { Self(0) }
  pub fn is_null(&self) -> bool { self.0 == 0 }
  #[inline(always)]
  pub fn is_array_klass(&self) -> bool {
    match self.get() {
      Some(cf) => cf.is_array_klass,
      None => false,
    }
  }
  pub fn get(&self) -> Option<&crate::class_loader::class_file::ClassFile> {
    // SAFETY: classes stay as long as the VM.
    unsafe { self.as_ptr().as_ref() }
  }
  #[inline(always)]
  pub fn address(&self) -> usize { self.0 as usize }
  #[inline(always)]
  pub fn as_ptr(&self) -> *const crate::class_loader::class_file::ClassFile { self.0 as usize as *const _ }
  pub fn from_ref(class: &crate::class_loader::class_file::ClassFile) -> Self {
    let address = class as *const _ as usize;
    debug_assert!(address <= u32::MAX as usize, "a class outside of the class space");
    Self(address as u32)
  }
}



/// A lightweight, `Copy` view over a heap object, built from its flat `Oop`
/// header (no `ObjectInstance` struct). Mirrors the `ObjectInstance` method
/// surface so the ~400 cold-path call sites keep compiling. All state derives
/// from `oop`: classname/layout from `oop.klass` (the ClassFile), fields from
/// `oop.data()` (the direct field-block pointer wired in the field-flatten
/// step), hash from `oop.hash`. Self-contained — no arena borrow — because
/// `oop.data()` already points at field slot 0. This is the vehicle for
/// retiring `ObjectInstance`.
#[derive(Copy, Clone)]
pub struct ObjectView {
  pub obj_ref: ju4,
  pub oop: OopHeader,
}

impl ObjectView {
  pub(crate) fn get(&self, field: &WellKnownField) -> Result<Slot> {
    field.read(self).ok_or_else(|| eyre!("{}.{} not in layout of {}", field.class, field.name, self.get_classname()))
  }
  pub(crate) fn put(&self, field: &WellKnownField, value: Slot) -> Result<()> { field.write(self, value) }

  #[inline(always)]
  pub fn new(obj_ref: ju4, oop: OopHeader) -> Self { Self { obj_ref, oop } }

  #[inline(always)]
  pub fn klass(&self) -> &crate::class_loader::class_file::ClassFile {
    // SAFETY: an ObjectView is only built for a live object whose Oop.klass is
    // a Box-pinned ClassFile (address-stable for VM lifetime).
    self.oop.klass.get().expect("ObjectView on object with null klass")
  }

  #[inline(always)]
  pub fn layout(&self) -> &crate::class_loader::class_file::FieldLayout {
    self.klass().field_layout()
  }

  #[inline(always)]
  pub fn get_classname(&self) -> &str { self.klass().get_name() }

  #[inline(always)]
  pub fn get_ref(&self) -> ju4 { self.obj_ref }

  /// The value of a field of this object (HotSpot obj->xxx_field(offset)).
  #[inline(always)]
  pub fn load_field(&self, field: FieldRef) -> types::Slot {
    // SAFETY: the field comes from this object's layout.
    unsafe { field.load(self.obj_ref, std::sync::atomic::Ordering::Relaxed) }
  }

  /// Set a field of this object, with the card mark for a reference.
  #[inline(always)]
  pub fn store_field(&self, field: FieldRef, value: types::Slot) {
    // SAFETY: as in `load_field`.
    unsafe { field.store(self.obj_ref, value, std::sync::atomic::Ordering::Relaxed) }
  }

  pub fn get_field(&self, fieldname: &str) -> Result<types::Slot> {
    if fieldname == "jfrTracing" { return Ok(types::Slot::int(0)); }
    if let Some(field) = self.layout().find_field_by_name(fieldname) {
      return Ok(self.load_field(field));
    }
    match fieldname {
      "AF_GETFIELD" => return Ok(types::Slot::int(0)),
      "AF_PUTFIELD" => return Ok(types::Slot::int(1)),
      "AF_GETSTATIC" => return Ok(types::Slot::int(2)),
      "AF_PUTSTATIC" => return Ok(types::Slot::int(3)),
      "AF_GETSTATIC_INIT" => return Ok(types::Slot::int(4)),
      "AF_PUTSTATIC_INIT" => return Ok(types::Slot::int(5)),
      "FT_UNCHECKED_REF" | "FT_CHECKED_REF" | "FT_LAST_WRAPPER" => return Ok(types::Slot::int(0)),
      _ => {}
    }
    Ok(types::Slot::NULL)
  }

  pub fn put_field(&self, fieldname: &str, fieldvalue: types::Slot) -> Result<()> {
    if let Some(field) = self.layout().find_field_by_name(fieldname) {
      self.store_field(field, fieldvalue);
      return Ok(());
    }
    Err(eyre!("field not found: {}.{}", self.get_classname(), fieldname))
  }

  /// Alias for put_field (ObjectInstance.new_field was identical — instances
  /// never add fields beyond the klass layout; it just writes an existing slot).
  pub fn new_field(&self, fieldname: &str, fieldvalue: types::Slot) -> Result<()> {
    self.put_field(fieldname, fieldvalue)
  }

}

impl fmt::Display for ObjectView {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "ObjectInstace {} {} {}", self.get_classname(), self.obj_ref, self.oop.hash)
  }
}

/// Element type of an array klass (HotSpot BasicType, with the element size of
/// the klass's layout helper). Elements are packed at their natural size;
/// references are compressed (see `compressed_oops`).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(u8)]
pub enum ElemType { Boolean, Byte, Char, Short, Int, Float, Long, Double, Ref }

/// arrayOopDesc::base_offset_in_bytes, for elements of 1 << `log2_size` bytes: right after the
/// length, or aligned.
pub const fn array_base_offset(log2_size: usize) -> usize { std::mem::size_of::<Oop>().next_multiple_of(1 << log2_size) }

/// arrayOopDesc::max_array_length, which is the same for all types: sizes of
/// objects in words fit in an int.
pub(crate) const MAX_ARRAY_LENGTH: i32 = i32::MAX - super::arena::OBJ_HEADER_SLOTS as i32;

#[inline(always)]
pub(crate) fn is_array_length(n: i32) -> bool { n as u32 <= MAX_ARRAY_LENGTH as u32 }

impl ElemType {
  /// The element type named by an array descriptor ("[I", "[[J", "[Lx;").
  pub fn of_array_name(name: &str) -> Option<Self> {
    Self::of_descriptor(name.strip_prefix('[')?)
  }

  /// The type of a value with this descriptor (Signature::basic_type).
  pub fn of_descriptor(desc: &str) -> Option<Self> { Self::of_type_char(*desc.as_bytes().first()?) }

  /// The type of a value whose descriptor begins with this character (char2type).
  pub(crate) fn of_type_char(first: u8) -> Option<Self> {
    Some(match first {
      b'Z' => Self::Boolean,
      b'B' => Self::Byte,
      b'C' => Self::Char,
      b'S' => Self::Short,
      b'I' => Self::Int,
      b'F' => Self::Float,
      b'J' => Self::Long,
      b'D' => Self::Double,
      b'L' | b'[' => Self::Ref,
      _ => return None,
    })
  }

  /// The type that objects of a class box (java_lang_boxing_object::basic_type).
  pub fn of_box(classname: &str) -> Option<Self> {
    Some(match classname.strip_prefix("java/lang/")? {
      "Boolean" => Self::Boolean,
      "Byte" => Self::Byte,
      "Character" => Self::Char,
      "Short" => Self::Short,
      "Integer" => Self::Int,
      "Float" => Self::Float,
      "Long" => Self::Long,
      "Double" => Self::Double,
      _ => return None,
    })
  }

  /// Layout helper log2_element_size.
  #[inline(always)]
  pub const fn log2_size(self) -> u32 {
    match self {
      Self::Boolean | Self::Byte => 0,
      Self::Char | Self::Short => 1,
      Self::Int | Self::Float | Self::Ref => 2,
      Self::Long | Self::Double => 3,
    }
  }

  /// The size of an array of `len` elements in slots, header included (arrayOopDesc::object_size).
  #[inline(always)]
  pub const fn array_slots(self, len: usize) -> usize {
    (self.base_offset() + (len << self.log2_size())).div_ceil(std::mem::size_of::<Slot>())
  }

  /// Where the elements of an array begin.
  #[inline(always)]
  pub const fn base_offset(self) -> usize { array_base_offset(self.log2_size() as usize) }

  /// Element `i` as a stack value.
  /// SAFETY: `base` is element 0 of an array of this type, longer than `i`.
  #[inline(always)]
  pub unsafe fn load(self, base: *const u8, i: usize) -> Slot {
    unsafe {
      match self {
        Self::Boolean | Self::Byte => Slot::int(*(base as *const i8).add(i) as i32),
        Self::Char => Slot::int(*(base as *const u16).add(i) as i32),
        Self::Short => Slot::int(*(base as *const i16).add(i) as i32),
        Self::Int | Self::Float => Slot::int(*(base as *const i32).add(i)),
        Self::Long | Self::Double => *(base as *const Slot).add(i),
        Self::Ref => (*(base as *const NarrowOop).add(i)).slot(),
      }
    }
  }

  /// Store a stack value into element `i`, without a card mark.
  /// SAFETY: as `load`.
  #[inline(always)]
  pub unsafe fn store(self, base: *mut u8, i: usize, v: Slot) {
    unsafe {
      match self {
        // typeArrayOopDesc::bool_at_put keeps the low bit.
        Self::Boolean => *base.add(i) = v.as_int() as u8 & 1,
        Self::Byte => *base.add(i) = v.as_int() as u8,
        Self::Char | Self::Short => *(base as *mut u16).add(i) = v.as_int() as u16,
        Self::Int | Self::Float => *(base as *mut i32).add(i) = v.as_int(),
        Self::Long | Self::Double => *(base as *mut Slot).add(i) = v,
        Self::Ref => *(base as *mut NarrowOop).add(i) = NarrowOop::encode(v.as_ref()),
      }
    }
  }
}

/// An instance field: its byte offset from the object's address, and its type,
/// which gives the width (HotSpot fieldDescriptor's offset and field_type).
/// Offset in bits 0-27, type in bits 28-31.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FieldRef(u32);

impl FieldRef {
  const TYPE_SHIFT: u32 = 28;

  pub fn new(offset: u32, ty: ElemType) -> Self {
    assert!(offset < 1 << Self::TYPE_SHIFT, "field offset {offset} too large");
    FieldRef(offset | (ty as u32) << Self::TYPE_SHIFT)
  }
  #[inline(always)]
  pub const fn bits(self) -> u32 { self.0 }
  /// SAFETY: `bits` comes from `FieldRef::bits`.
  #[inline(always)]
  pub const unsafe fn from_bits(bits: u32) -> Self { FieldRef(bits) }
  #[inline(always)]
  pub const fn offset(self) -> usize { (self.0 & ((1 << Self::TYPE_SHIFT) - 1)) as usize }
  #[inline(always)]
  pub const fn ty(self) -> ElemType {
    // SAFETY: `new` stored an ElemType there.
    unsafe { std::mem::transmute((self.0 >> Self::TYPE_SHIFT) as u8) }
  }

  /// One of `types`, tested without a jump table: the interpreter does this on
  /// every field access.
  #[inline(always)]
  const fn is_any(self, types: u32) -> bool { (types >> (self.0 >> Self::TYPE_SHIFT)) & 1 != 0 }
  const REF: u32 = 1 << ElemType::Ref as u32;
  const FOUR_BYTES: u32 = 1 << ElemType::Int as u32 | 1 << ElemType::Float as u32 | Self::REF;
  const EIGHT_BYTES: u32 = 1 << ElemType::Long as u32 | 1 << ElemType::Double as u32;

  /// A long or double, which takes two stack slots.
  #[inline(always)]
  pub const fn is_wide(self) -> bool { self.is_any(Self::EIGHT_BYTES) }

  /// A field of type `ty` at the address `p` as a stack value.
  /// SAFETY: `p` is the address of such a field in a live object.
  #[inline(always)]
  pub unsafe fn load_at(p: usize, ty: ElemType, order: std::sync::atomic::Ordering) -> Slot {
    use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8};
    unsafe {
      match ty {
        ElemType::Ref => NarrowOop((*(p as *const AtomicU32)).load(order)).slot(),
        ElemType::Int | ElemType::Float => Slot((*(p as *const AtomicU32)).load(order) as u64),
        ElemType::Long | ElemType::Double => Slot((*(p as *const AtomicU64)).load(order)),
        ElemType::Char => Slot::int((*(p as *const AtomicU16)).load(order) as i32),
        ElemType::Short => Slot::int((*(p as *const AtomicU16)).load(order) as i16 as i32),
        ElemType::Boolean | ElemType::Byte => Slot::int((*(p as *const AtomicU8)).load(order) as i8 as i32),
      }
    }
  }

  /// Store a stack value in a field of type `ty` at the address `p`, with the
  /// card mark for a reference.
  /// SAFETY: as `load_at`.
  #[inline(always)]
  pub unsafe fn store_at(p: usize, ty: ElemType, v: Slot, order: std::sync::atomic::Ordering) {
    use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8};
    unsafe {
      match ty {
        ElemType::Ref => {
          (*(p as *const AtomicU32)).store(NarrowOop::encode(v.as_ref()).0, order);
          super::cardtable::mark(p as *const NarrowOop);
        }
        ElemType::Int | ElemType::Float => (*(p as *const AtomicU32)).store(v.0 as u32, order),
        ElemType::Long | ElemType::Double => (*(p as *const AtomicU64)).store(v.0, order),
        // A boolean keeps its low bit (InterpreterMacroAssembler, T_BOOLEAN store).
        ElemType::Boolean => (*(p as *const AtomicU8)).store(v.0 as u8 & 1, order),
        ElemType::Byte => (*(p as *const AtomicU8)).store(v.0 as u8, order),
        ElemType::Char | ElemType::Short => (*(p as *const AtomicU16)).store(v.0 as u16, order),
      }
    }
  }

  /// The field of the object at `obj` as a stack value.
  /// SAFETY: `obj` is a live instance of the declaring class or a subclass.
  #[inline(always)]
  pub unsafe fn load(self, obj: ju4, order: std::sync::atomic::Ordering) -> Slot {
    let p = obj as usize + self.offset();
    unsafe {
      if self.is_any(Self::REF) { return Self::load_at(p, ElemType::Ref, order); }
      if self.is_any(Self::FOUR_BYTES) { return Self::load_at(p, ElemType::Int, order); }
      if self.is_wide() { return Self::load_at(p, ElemType::Long, order); }
      Self::load_at(p, self.ty(), order)
    }
  }

  /// Store a stack value, with the card mark for a reference.
  /// SAFETY: as `load`.
  #[inline(always)]
  pub unsafe fn store(self, obj: ju4, v: Slot, order: std::sync::atomic::Ordering) {
    let p = obj as usize + self.offset();
    unsafe {
      if self.is_any(Self::REF) { return Self::store_at(p, ElemType::Ref, v, order); }
      if self.is_any(Self::FOUR_BYTES) { return Self::store_at(p, ElemType::Int, v, order); }
      if self.is_wide() { return Self::store_at(p, ElemType::Long, v, order); }
      Self::store_at(p, self.ty(), v, order)
    }
  }
}

/// Reflection::widen: `v` of primitive type `from` as type `to`, or None if
/// there is no widening conversion.
pub fn widen(v: Slot, from: ElemType, to: ElemType) -> Option<Slot> {
  use ElemType::*;
  if from == to { return Some(v); }
  Some(match (from, to) {
    (Byte, Short) | (Byte | Char | Short, Int) => v,
    (Byte | Char | Short | Int, Long) => Slot::long(v.as_int() as i64),
    (Byte | Char | Short | Int, Float) => Slot::float(v.as_int() as f32),
    (Long, Float) => Slot::float(v.as_long() as f32),
    (Byte | Char | Short | Int, Double) => Slot::double(v.as_int() as f64),
    (Long, Double) => Slot::double(v.as_long() as f64),
    (Float, Double) => Slot::double(v.as_float() as f64),
    _ => return None,
  })
}

/// The byte `bastore` writes: it serves byte[] and boolean[], and keeps only the
/// low bit for the latter (TemplateTable::bastore tests the layout helper).
/// SAFETY: `arr` is the address of a live byte[] or boolean[].
#[inline(always)]
pub unsafe fn bastore_value(arr: ju4, v: i32) -> i8 {
  let k = unsafe { (*(arr as *const Oop)).klass };
  if matches!(k.get(), Some(cf) if cf.array_elem == ElemType::Boolean) { (v & 1) as i8 } else { v as i8 }
}

/// A lightweight, `Copy` view over a heap array, built from its flat `Oop`
/// header. Mirrors the `ArrayInstance` method surface so callers keep compiling.
/// All state derives from `oop`: classname from `oop.klass`, elements from
/// `oop.data()`/`oop.len`, hash from `oop.hash`.
#[derive(Copy, Clone)]
pub struct ArrayView {
  pub obj_ref: ju4,
  pub oop: OopHeader,
}

impl ArrayView {
  #[inline(always)]
  pub fn new(obj_ref: ju4, oop: OopHeader) -> Self { Self { obj_ref, oop } }

  #[inline(always)]
  pub fn klass(&self) -> &crate::class_loader::class_file::ClassFile {
    self.oop.klass.get().expect("ArrayView on array with null klass")
  }

  #[inline(always)]
  pub fn get_classname(&self) -> &str { self.klass().get_name() }

  #[inline(always)]
  pub fn len(&self) -> usize { self.oop.len as usize }

  #[inline(always)]
  pub fn get_ref(&self) -> ju4 { self.obj_ref }

  #[inline(always)]
  pub fn elem_type(&self) -> ElemType { self.klass().array_elem }

  /// Address of element 0.
  #[inline(always)]
  fn base(&self) -> *mut u8 { Oop::elements(self.obj_ref, self.elem_type()) }

  fn check_index(&self, index: usize) -> Result<()> {
    if index >= self.len() {
      return Err(eyre!("ArrayIndexOutOfBounds: index {} out of bounds for length {}", index, self.len()));
    }
    Ok(())
  }

  #[inline(always)]
  pub fn get(&self, index: usize) -> Result<Slot> {
    self.check_index(index)?;
    Ok(unsafe { self.elem_type().load(self.base(), index) })
  }

  #[inline(always)]
  pub fn set(&self, index: usize, value: Slot) -> Result<()> {
    self.check_index(index)?;
    let elem = self.elem_type();
    unsafe { elem.store(self.base(), index, value); }
    if elem == ElemType::Ref {
      super::cardtable::mark(unsafe { (self.base() as *mut NarrowOop).add(index) });
    }
    Ok(())
  }

  /// The elements as stack values.
  pub fn iter(&self) -> impl ExactSizeIterator<Item = Slot> + 'static {
    let (elem, base) = (self.elem_type(), self.base());
    (0..self.len()).map(move |i| unsafe { elem.load(base, i) })
  }

  /// The elements of a reference array.
  #[inline(always)]
  pub fn refs(&self) -> &[NarrowOop] {
    assert!(self.elem_type() == ElemType::Ref, "{} is not a reference array", self);
    unsafe { std::slice::from_raw_parts(self.base() as *const NarrowOop, self.len()) }
  }

  /// The elements of a byte[] or boolean[].
  #[inline(always)]
  pub fn bytes(&self) -> &[u8] {
    assert!(self.elem_type().log2_size() == 0, "{} is not a byte array", self);
    unsafe { std::slice::from_raw_parts(self.base(), self.len()) }
  }

  /// The elements of a byte[], to write.
  #[inline(always)]
  pub fn bytes_mut(&mut self) -> &mut [u8] {
    assert!(self.elem_type() == ElemType::Byte, "{} is not a byte array", self);
    unsafe { std::slice::from_raw_parts_mut(self.base(), self.len()) }
  }

  /// The elements of an int[].
  #[inline(always)]
  pub fn ints(&self) -> &[i32] {
    assert!(self.elem_type() == ElemType::Int, "{} is not an int array", self);
    unsafe { std::slice::from_raw_parts(self.base() as *const i32, self.len()) }
  }

  /// The elements of an int[], to write.
  #[inline(always)]
  pub fn ints_mut(&mut self) -> &mut [i32] {
    assert!(self.elem_type() == ElemType::Int, "{} is not an int array", self);
    unsafe { std::slice::from_raw_parts_mut(self.base() as *mut i32, self.len()) }
  }

  pub fn get_string(&self) -> Result<String> {
    Ok(self.bytes().iter().map(|&b| b as char).collect())
  }
}

impl fmt::Display for ArrayView {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "ArrayView {} {} ({})", self.get_classname(), self.obj_ref, self.len())
  }
}


/// A well-known field, looked up once in its declaring class's layout (HotSpot
/// javaClasses.cpp: java_lang_invoke_MethodHandle::_form_offset,
/// java_lang_invoke_LambdaForm::_vmentry_offset, the injected MemberName
/// vmtarget/vmindex offsets, java_lang_invoke_DirectMethodHandle::_member_offset).
/// A field keeps its offset in every subclass of the declaring class.
pub(crate) struct WellKnownField {
  field: std::sync::atomic::AtomicU32,
  class: &'static str,
  name: &'static str,
}

impl WellKnownField {
  const UNSET: u32 = u32::MAX;
  pub(crate) const fn new(class: &'static str, name: &'static str) -> Self {
    Self { field: std::sync::atomic::AtomicU32::new(Self::UNSET), class, name }
  }

  #[inline(always)]
  fn known(&self) -> Option<FieldRef> {
    let bits = self.field.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: only `field_of` stores other values than UNSET.
    if bits == Self::UNSET { None } else { Some(unsafe { FieldRef::from_bits(bits) }) }
  }

  /// Read the field of `obj` (an instance of the declaring class or a subclass).
  #[inline]
  pub(crate) fn read(&self, obj: &ObjectView) -> Option<Slot> {
    Some(obj.load_field(self.field_of(obj)?))
  }

  /// Read the field straight off the object (HotSpot `obj->long_field(offset)`),
  /// once it is known. None until a first `read` has resolved it.
  /// SAFETY: `obj_ref` must be a live instance of the declaring class (or a
  /// subclass).
  #[inline(always)]
  pub(crate) unsafe fn read_raw(&self, obj_ref: u64) -> Option<Slot> {
    Some(unsafe { self.known()?.load(obj_ref, std::sync::atomic::Ordering::Relaxed) })
  }

  #[inline]
  fn field_of(&self, obj: &ObjectView) -> Option<FieldRef> {
    self.known().or_else(|| {
      let f = obj.layout().find_field(self.class, self.name)?;
      self.field.store(f.bits(), std::sync::atomic::Ordering::Relaxed);
      Some(f)
    })
  }

  /// Write the field of `obj`; Err if its class doesn't declare/inherit it.
  pub(crate) fn write(&self, obj: &ObjectView, value: Slot) -> Result<()> {
    let f = self.field_of(obj)
      .ok_or_else(|| eyre!("{}.{} not in layout of {}", self.class, self.name, obj.get_classname()))?;
    obj.store_field(f, value);
    Ok(())
  }
}

/// java.lang.Class's injected `klass` field (HotSpot java_lang_Class::
/// _klass_offset): the mirror's `*const ClassFile`, null for primitive
/// mirrors. A raw non-oop long (`J`), never traced by the GC.
pub(crate) static CLASS_KLASS: WellKnownField = WellKnownField::new("java/lang/Class", "klass");

// Those of classes that others extend: a subclass can have fields with the same names.
macro_rules! well_known_fields {
  ($($class:literal: $($constant:ident = $name:literal),+;)+) => { $($(
    pub(crate) static $constant: WellKnownField = WellKnownField::new($class, $name);
  )+)+ };
}
well_known_fields! {
  "java/lang/Throwable": THROWABLE_BACKTRACE = "backtrace", THROWABLE_CAUSE = "cause", THROWABLE_DEPTH = "depth",
    THROWABLE_MESSAGE = "detailMessage", THROWABLE_STACKTRACE = "stackTrace";
  "java/lang/Thread": THREAD_EETOP = "eetop", THREAD_HOLDER = "holder", THREAD_INTERRUPTED = "interrupted", THREAD_NAME = "name",
    THREAD_PARK_BLOCKER = "parkBlocker", THREAD_TID = "tid";
  "java/lang/NullPointerException": NPE_MESSAGE_STATE = "extendedMessageState";
  "java/lang/ThreadGroup": THREAD_GROUP_PARENT = "parent";
  "java/lang/ClassLoader": LOADER_NAME = "name", LOADER_NAME_AND_ID = "nameAndId", LOADER_PARALLEL_LOCK_MAP = "parallelLockMap",
    LOADER_PARENT = "parent", LOADER_UNNAMED_MODULE = "unnamedModule";
  "java/lang/ref/Reference": REFERENCE_REFERENT = "referent";
  "java/util/concurrent/locks/AbstractOwnableSynchronizer": SYNCHRONIZER_OWNER = "exclusiveOwnerThread";
}
