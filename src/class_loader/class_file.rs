use std::{
  fmt, fs,
  path::Path,
  sync::Arc,
};

use color_eyre::eyre::{eyre, Result};
use log::debug;

/// Map the current OS thread to a stable nonzero u64 id, used to track which
/// thread owns a class's <clinit> for recursive-entry detection. Lazily assigns
/// a counter-based id the first time each thread calls this; the assignment is
/// stable for the thread's lifetime.
#[inline]
fn current_tid_u64() -> u64 {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1); // start at 1 so 0 = "no owner"
    thread_local! {
        static MY_TID: Cell<u64> = const { Cell::new(0) };
    }
    MY_TID.with(|c| {
        let v = c.get();
        if v != 0 {
            v
        } else {
            let assigned = COUNTER.fetch_add(1, Ordering::Relaxed);
            c.set(assigned);
            assigned
        }
    })
}

/// `super_depth` sentinels. Valid depths are 0..=PRIMARY_SUPER_LIMIT.
/// SUPERS_UNBUILT: nothing computed yet. SUPERS_BUILDING: one thread has
/// claimed the build (ClassLoader::build_supers) and is filling
/// primary_supers/secondary_supers; every other thread waits for the
/// Release-store of the final depth instead of building (and dropping the
/// old secondary_supers Vec) concurrently.
pub const SUPERS_UNBUILT: u8 = u8::MAX;
pub const SUPERS_BUILDING: u8 = u8::MAX - 1;

/// Start of the static-field offset range on a Class mirror (see
/// ClassFile::get_static_field_offset). Far above any instance byte offset
/// of java.lang.Class, the analogue of HotSpot's offset_of_static_fields.
pub const STATIC_FIELD_OFFSET_BASE: i64 = 1 << 16;

/// One itable offset-table entry (HotSpot itableOffsetEntry + its
/// itableMethodEntry block, klassVtable.hpp): for interface `iface`, the
/// receiver-class vtable slot implementing the interface's method at each
/// index of `iface.get_methods()` (-1 = no itable method: static, private,
/// <clinit>, or not implemented → AbstractMethodError via the slow path).
#[derive(Debug, Clone)]
pub struct ItableEntry {
  pub iface: *const ClassFile,
  pub slots: Box<[i32]>,
}

/// An invokeinterface call site's link-time selection data (HotSpot
/// ResolvedMethodEntry for invokeinterface: the resolved interface klass and
/// the method's itable index).
#[derive(Debug, Clone, Copy)]
pub struct ItableRef {
  pub iface: *const ClassFile,
  pub index: u32,
}

/// The selected method (HotSpot vtableEntry::_method).
#[derive(Copy, Clone, PartialEq)]
#[repr(transparent)]
pub struct VTableEntry(pub(crate) *const methods::MethodInfo);

impl std::ops::Deref for VTableEntry {
  type Target = methods::MethodInfo;
  // SAFETY: a method, which stays as long as the VM.
  #[inline(always)]
  fn deref(&self) -> &methods::MethodInfo { unsafe { &*self.0 } }
}

impl std::fmt::Debug for VTableEntry {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}{}", self.get_name(), self.get_descriptor()) }
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub enum TosState {
  Int, Long, Float, Double, Ref,
}

impl TosState {
  pub fn from_descriptor(desc: &str) -> Self {
    match desc.as_bytes().first() {
      Some(b'I') | Some(b'Z') | Some(b'B') | Some(b'C') | Some(b'S') => TosState::Int,
      Some(b'J') => TosState::Long,
      Some(b'F') => TosState::Float,
      Some(b'D') => TosState::Double,
      _ => TosState::Ref,
    }
  }
  pub fn is_wide(&self) -> bool {
    matches!(self, TosState::Long | TosState::Double)
  }
}

#[derive(Debug, Copy, Clone)]
pub struct ResolvedFieldEntry {
  pub field: crate::runtime::types::FieldRef,
  pub tos_state: TosState,
  pub is_volatile: bool,
}

impl ResolvedFieldEntry {
  /// The field's value in the object at `obj`. A volatile read is sequentially
  /// consistent (JLS 17.4: with the store below it keeps Dekker-style
  /// exclusion); on x86 every load is, given such stores.
  /// SAFETY: `obj` is a live instance of the class that declares the field.
  #[inline(always)]
  pub unsafe fn load(&self, obj: crate::utils::ju4) -> Slot {
    use std::sync::atomic::Ordering;
    unsafe {
      if cfg!(target_arch = "x86_64") { self.field.load(obj, Ordering::Acquire) }
      else if self.is_volatile { self.field.load(obj, Ordering::SeqCst) }
      else { self.field.load(obj, Ordering::Relaxed) }
    }
  }

  /// `load` of a field known to be of type `ty`.
  /// SAFETY: as `load`.
  #[inline(always)]
  pub unsafe fn load_as(&self, obj: crate::utils::ju4, ty: crate::runtime::types::ElemType) -> Slot {
    use std::sync::atomic::Ordering;
    let p = obj as usize + self.field.offset();
    let order = if cfg!(target_arch = "x86_64") { Ordering::Acquire }
      else if self.is_volatile { Ordering::SeqCst }
      else { Ordering::Relaxed };
    unsafe { crate::runtime::types::FieldRef::load_at(p, ty, order) }
  }

  /// `store` to a field known to be of type `ty`.
  /// SAFETY: as `load`.
  #[inline(always)]
  pub unsafe fn store_as(&self, obj: crate::utils::ju4, value: Slot, ty: crate::runtime::types::ElemType) {
    use std::sync::atomic::Ordering;
    let p = obj as usize + self.field.offset();
    unsafe {
      if self.is_volatile { crate::runtime::types::FieldRef::store_at(p, ty, value, Ordering::SeqCst) }
      else { crate::runtime::types::FieldRef::store_at(p, ty, value, Ordering::Relaxed) }
    }
  }

  /// Write the field. After a volatile write comes a StoreLoad barrier
  /// (TemplateTable::putfield_or_static), here part of the store.
  /// SAFETY: as `load`.
  #[inline(always)]
  pub unsafe fn store(&self, obj: crate::utils::ju4, value: Slot) {
    use std::sync::atomic::Ordering;
    unsafe {
      if self.is_volatile { self.field.store(obj, value, Ordering::SeqCst) }
      else { self.field.store(obj, value, Ordering::Relaxed) }
    }
  }
}


/// ResolvedFieldEntry of a getstatic/putstatic: the class that declares the
/// field (field_holder) and the field's index among its statics.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedStaticEntry {
  pub holder: *const ClassFile,
  pub index: u16,
  pub tos_state: TosState,
  pub is_volatile: bool,
}

impl ResolvedStaticEntry {
  #[cfg(jit)]
  pub(crate) fn holder_class<'a>(&self) -> &'a ClassFile {
    // SAFETY: classes stay as long as the VM.
    unsafe { &*self.holder }
  }

  /// The field's value. The load is an acquire, which is what a volatile read
  /// needs and costs nothing extra on x86.
  #[inline(always)]
  pub fn load(&self) -> Slot {
    // SAFETY: the holder is Box-pinned and `index` was resolved against it.
    Slot(unsafe { (*(*self.holder).static_field_addr(self.index as usize)).load(std::sync::atomic::Ordering::Acquire) })
  }

  /// Write the field. After a volatile write comes a StoreLoad barrier
  /// (TemplateTable::putfield_or_static), here part of the store.
  #[inline(always)]
  pub fn store(&self, value: Slot) {
    use std::sync::atomic::Ordering;
    let order = if self.is_volatile { Ordering::SeqCst } else { Ordering::Release };
    // SAFETY: as in `load`.
    unsafe {
      let holder = &*self.holder;
      if self.tos_state == TosState::Ref { holder.record_modified_oops(); }
      (*holder.static_field_addr(self.index as usize)).store(value.0, order)
    }
  }
}

/// A ResolvedFieldEntry stored inline in the per-class cache array, like
/// HotSpot's ConstantPoolCache _resolved_field_entries: one word per CP index,
/// no separately allocated entry to chase. 0 = unresolved.
pub struct FieldEntryCell(std::sync::atomic::AtomicU64);

impl FieldEntryCell {
  const VALID: u64 = 1 << 63;
  #[inline(always)]
  pub fn get(&self) -> Option<ResolvedFieldEntry> {
    let w = self.0.load(std::sync::atomic::Ordering::Acquire);
    if w == 0 { return None; }
    let tos_state = match (w >> 32) as u8 {
      0 => TosState::Int, 1 => TosState::Long, 2 => TosState::Float, 3 => TosState::Double, _ => TosState::Ref,
    };
    Some(ResolvedFieldEntry {
      // SAFETY: `set` stored it.
      field: unsafe { crate::runtime::types::FieldRef::from_bits(w as u32) },
      tos_state,
      is_volatile: (w >> 40) & 1 != 0,
    })
  }
  pub fn set(&self, e: ResolvedFieldEntry) {
    let tos = match e.tos_state {
      TosState::Int => 0u64, TosState::Long => 1, TosState::Float => 2, TosState::Double => 3, TosState::Ref => 4,
    };
    let w = Self::VALID | e.field.bits() as u64 | (tos << 32) | ((e.is_volatile as u64) << 40);
    self.0.store(w, std::sync::atomic::Ordering::Release);
  }
}

unsafe impl crate::runtime::concurrent_map::ZeroIsUnset for FieldEntryCell {}

impl std::fmt::Debug for FieldEntryCell {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:?}", self.get()) }
}

impl Clone for FieldEntryCell {
  fn clone(&self) -> Self { FieldEntryCell(std::sync::atomic::AtomicU64::new(self.0.load(std::sync::atomic::Ordering::Acquire))) }
}

#[derive(Debug, Clone)]
/// Field order is the call path's access order (HotSpot keeps a call site's
/// ResolvedMethodEntry compact): the flags and the cached target first, the
/// names (cold: linking, natives, stack traces) last.
#[repr(C)]
pub struct ResolvedMethod {
  /// The call site's static VM intrinsic (HotSpot Method::intrinsic_id,
  /// fixed at link time; JavaThread::static_intrinsic_id), 0 = none.
  pub intrinsic_id: u16,
  pub arg_slots: u16,
  pub is_native: bool,
  /// MethodHandle.linkTo* signature-polymorphic intrinsic (HotSpot
  /// vmIntrinsics::_linkToStatic etc.), assigned at link time: MH_LINK_*.
  pub mh_link: u8,
  pub cached_code: Option<&'static CachedMethodCode>,
  pub declaring_class: Arc<str>,
  pub method_name: Arc<str>,
  pub method_desc: Arc<str>,
  /// Linked native handler, set on the first call (Method::native_function).
  pub native_link: crate::native::native_args::NativeLink,
  /// How the interpreter enters the target, chosen once at link time.
  pub entry: MethodEntry,
}

/// The kind of interpreter entry a resolved call uses, as HotSpot chooses
/// Method::_from_interpreted_entry when it links the method
/// (AbstractInterpreter::method_kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodEntry {
  /// Native, intrinsic or not yet known: the general path.
  General,
  /// Plain bytecode (MethodKind zerolocals) with `cached_code`, static.
  Static,
  /// Plain bytecode with `cached_code`, called on a receiver.
  Receiver,
  /// The same for a synchronized method (zerolocals_synchronized).
  StaticSynchronized,
  ReceiverSynchronized,
}

impl ResolvedMethod {
  /// Choose the entry; call once the other fields are final.
  pub fn linked(mut self) -> Self {
    self.entry = match &self.cached_code {
      Some(c) if !self.is_native && self.intrinsic_id == 0 && self.mh_link == MH_LINK_NONE
        && !c.method_ptr.is_null() && !c.class_ptr.is_null() =>
        match (c.is_static, c.is_synchronized) {
          (true, false) => MethodEntry::Static,
          (false, false) => MethodEntry::Receiver,
          (true, true) => MethodEntry::StaticSynchronized,
          (false, true) => MethodEntry::ReceiverSynchronized,
        },
      _ => MethodEntry::General,
    };
    self
  }
}

pub const MH_LINK_NONE: u8 = 0;
pub const MH_LINK_STATIC: u8 = 1;
pub const MH_LINK_SPECIAL: u8 = 2;
pub const MH_LINK_VIRTUAL: u8 = 3;
pub const MH_LINK_INTERFACE: u8 = 4;

/// vmIntrinsics::find_id for the MethodHandle.linkTo* family.
pub fn mh_link_id(class_name: &str, method_name: &str) -> u8 {
  if class_name != "java/lang/invoke/MethodHandle" { return MH_LINK_NONE; }
  match method_name {
    "linkToStatic" => MH_LINK_STATIC,
    "linkToSpecial" => MH_LINK_SPECIAL,
    "linkToVirtual" => MH_LINK_VIRTUAL,
    "linkToInterface" => MH_LINK_INTERFACE,
    _ => MH_LINK_NONE,
  }
}

#[derive(Debug, Clone)]
pub struct FieldEntry {
  pub name: Arc<str>,
  pub descriptor: Arc<str>,
  pub declaring_class: Arc<str>,
  pub field: crate::runtime::types::FieldRef,
  pub is_volatile: bool,
}

/// The instance fields of a class, laid out as HotSpot does
/// (classfile/fieldLayoutBuilder.cpp).
#[derive(Debug, Clone, Default)]
pub struct FieldLayout {
  /// Superclass fields first, each class's in declaration order.
  pub entries: Vec<FieldEntry>,
  /// Of an instance, in slots, header included.
  pub size: usize,
  /// Byte offsets of the reference fields (InstanceKlass::nonstatic_oop_maps):
  /// exactly the fields the collector follows.
  pub oop_offsets: Vec<u32>,
  /// Of a subclass of java.lang.ref.Reference (an InstanceRefKlass).
  pub reference: Option<ReferenceFields>,
}

/// HotSpot's ReferenceType: how strongly a Reference holds its referent, from the
/// strongest on.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReferenceKind { Soft, Weak, Final, Phantom }

/// Byte offsets of the fields of a Reference that the collector knows (java_lang_ref_Reference).
#[derive(Copy, Clone, Debug)]
pub struct ReferenceFields {
  pub kind: ReferenceKind,
  pub referent: u32,
  pub discovered: u32,
  pub next: u32,
  /// java_lang_ref_SoftReference::timestamp. Only a soft one has it.
  pub timestamp: Option<u32>,
}

impl ReferenceFields {
  /// InstanceKlass::reference_type: that of the superclass, or else by the name of the class.
  fn of(super_layout: Option<&FieldLayout>, class_name: &str, entries: &[FieldEntry]) -> Option<Self> {
    if let Some(inherited) = super_layout.and_then(|l| l.reference) { return Some(inherited); }
    let kind = match class_name {
      "java/lang/ref/SoftReference" => ReferenceKind::Soft,
      "java/lang/ref/WeakReference" => ReferenceKind::Weak,
      "java/lang/ref/FinalReference" => ReferenceKind::Final,
      "java/lang/ref/PhantomReference" => ReferenceKind::Phantom,
      _ => return None,
    };
    let offset = |name: &str| entries.iter().find(|e| &*e.name == name).map(|e| e.field.offset() as u32);
    Some(ReferenceFields { kind, referent: offset("referent")?, discovered: offset("discovered")?, next: offset("next")?, timestamp: offset("timestamp") })
  }
}

impl FieldLayout {
  /// FieldLayoutBuilder::compute_regular_layout: the class's primitive fields
  /// from the largest to the smallest, then its references, or the references first
  /// if the superclass ends with one, so that the collector has one block of them.
  /// Each in the smallest hole that fits it, a superclass's holes included, or else
  /// at the end.
  pub fn build(super_layout: Option<&FieldLayout>, class_name: &str, fields: &[(&str, &str, bool)]) -> Self {
    use crate::runtime::types::{ElemType, FieldRef, INSTANCE_BASE_OFFSET};
    let align_up = |n: u32, a: u32| (n + a - 1) & !(a - 1);
    let mut entries = super_layout.map(|l| l.entries.clone()).unwrap_or_default();

    // FieldLayout::reconstruct_layout and fill_holes.
    let mut taken: Vec<(u32, u32)> = entries.iter()
      .map(|e| (e.field.offset() as u32, 1 << e.field.ty().log2_size())).collect();
    taken.sort_unstable();
    let super_ends_with_oop = entries.iter().max_by_key(|e| e.field.offset()).is_some_and(|e| e.field.ty() == ElemType::Ref);
    let mut holes: Vec<(u32, u32)> = Vec::new(); // [start, end), ascending
    let mut end = INSTANCE_BASE_OFFSET as u32;
    for (offset, size) in taken {
      if offset > end { holes.push((end, offset)); }
      end = offset + size;
    }

    let types: Vec<ElemType> = fields.iter()
      .map(|(_, desc, _)| ElemType::of_descriptor(desc).expect("field descriptor")).collect();
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by_key(|&i| match types[i] {
      ElemType::Ref => if super_ends_with_oop { 0 } else { u32::MAX },
      t => 4 - t.log2_size(),
    });
    let mut offsets = vec![0; fields.len()];
    for i in order {
      let size = 1 << types[i].log2_size();
      let best = (0..holes.len()).rev()
        .filter(|&h| align_up(holes[h].0, size) + size <= holes[h].1)
        .reduce(|best, h| if holes[h].1 - holes[h].0 < holes[best].1 - holes[best].0 { h } else { best });
      offsets[i] = match best {
        Some(h) => {
          let (lo, hi) = holes[h];
          let offset = align_up(lo, size);
          let rest = [(lo, offset), (offset + size, hi)];
          holes.splice(h..=h, rest.into_iter().filter(|(lo, hi)| lo < hi));
          offset
        }
        None => {
          let offset = align_up(end, size);
          if offset > end { holes.push((end, offset)); }
          end = offset + size;
          offset
        }
      };
    }

    let declaring_class: Arc<str> = Arc::from(class_name);
    for (i, (name, desc, is_volatile)) in fields.iter().enumerate() {
      entries.push(FieldEntry {
        name: Arc::from(*name),
        descriptor: Arc::from(*desc),
        declaring_class: declaring_class.clone(),
        field: FieldRef::new(offsets[i], types[i]),
        is_volatile: *is_volatile,
      });
    }
    let mut oop_offsets: Vec<u32> = entries.iter()
      .filter(|e| e.field.ty() == ElemType::Ref).map(|e| e.field.offset() as u32).collect();
    oop_offsets.sort_unstable();
    let size = (end as usize).div_ceil(std::mem::size_of::<Slot>());
    let reference = ReferenceFields::of(super_layout, class_name, &entries);
    FieldLayout { entries, size, oop_offsets, reference }
  }

  pub fn find_field(&self, declaring_class: &str, field_name: &str) -> Option<crate::runtime::types::FieldRef> {
    self.find_entry(declaring_class, field_name).map(|e| e.field)
  }

  pub fn find_entry(&self, declaring_class: &str, field_name: &str) -> Option<&FieldEntry> {
    self.entries.iter().find(|e| &*e.name == field_name && &*e.declaring_class == declaring_class)
  }

  /// The field of this name in the most derived class that has one.
  pub fn find_field_by_name(&self, field_name: &str) -> Option<crate::runtime::types::FieldRef> {
    self.entries.iter().rev().find(|e| &*e.name == field_name).map(|e| e.field)
  }

  pub fn find_entry_by_offset(&self, offset: i64) -> Option<&FieldEntry> {
    self.entries.iter().find(|e| e.field.offset() as i64 == offset)
  }
}

#[derive(Debug, Clone)]
/// Field order is the call path's access order: the inline-cache check
/// (receiver klass, flags, slot) and the cached target first; the names and
/// the native link (linking and cold paths) last.
#[repr(C)]
pub struct ResolvedVirtual {
  pub receiver_klass: u64,
  pub arg_count: usize,
  pub vtable_slot: i32,
  /// Link-time summary for the interpreter's inline-cache check: a receiver
  /// whose klass is exactly `receiver_klass` dispatches straight to
  /// `cached_code` (bytecode, not native, not intrinsic, a real vtable slot).
  pub mono_fast: bool,
  pub is_native: bool,
  /// The method selected for `receiver_klass` may be a VM intrinsic (HotSpot
  /// Method::intrinsic_id, fixed at link time). False → a receiver of exactly
  /// `receiver_klass` dispatches straight to `cached_code`.
  pub intrinsic: bool,
  /// invokeinterface sites whose resolved method is an interface method:
  /// select through the receiver's itable. None for invokevirtual and for
  /// invokeinterface of a java/lang/Object method (vtable-selected).
  pub itable: Option<ItableRef>,
  // Pre-resolved method code for zero-cost frame push (None = needs re-resolution)
  pub cached_code: Option<&'static CachedMethodCode>,
  pub declaring_class: Arc<str>,
  pub method_name: Arc<str>,
  pub method_desc: Arc<str>,
  /// INVOKEHANDLE_SLOT: the linked adapter `*const MethodInfo` (HotSpot's
  /// invokehandle CP-cache entry Method*); its appendix is in the caller's
  /// resolved_references at the same cp index. 0 otherwise.
  pub linked_method: usize,
  /// Linked native handler of a statically bound native target (PRIVATE_DIRECT
  /// / final), set on the first call (Method::native_function).
  pub native_link: crate::native::native_args::NativeLink,
}

#[derive(Clone, Debug)]
/// Frame-push fields first, in one cache line (HotSpot: the Method* /
/// ConstMethod fields the interpreter's method entry reads).
#[repr(C)]
pub struct CachedMethodCode {
  /// `code`'s bytes (the Vec is never resized once shared; `code` keeps
  /// them alive), so a frame push needs no Arc/Vec indirection.
  pub code_ptr: *const u8,
  pub code_len: usize,
  pub max_locals: u16,
  pub max_stack: u16,
  /// ACC_SYNCHRONIZED + ACC_STATIC bits cached at resolution time. The
  /// interpreter checks these on every push to decide whether to acquire
  /// the implicit method-monitor (JVMS §2.11.10). Without caching, every
  /// Java method call would walk the class hierarchy via _find_method
  /// just to learn "no, this method isn't synchronized" — see
  /// acquire_method_monitor_if_synchronized in src/runtime/jvm/frames.rs.
  ///
  /// Real HotSpot stores ACC_SYNCHRONIZED as a bit in
  /// Method::_access_flags and reads it via a single masked load.
  pub is_synchronized: bool,
  pub is_static: bool,
  /// Possibly a VM intrinsic (HotSpot Method::intrinsic_id), so not to be entered directly.
  pub may_be_intrinsic: bool,
  pub class_ptr: *const ClassFile,
  /// Stable `*const MethodInfo` for this method (our "Method*", from the
  /// address-stable Methods table). Null if unresolved (synthetic/Holder
  /// methods not in a Methods table). Frame push stores this instead of
  /// cloning method_name/method_desc.
  pub method_ptr: *const crate::class_loader::methods::MethodInfo,
  pub code: Arc<Vec<u8>>,
  pub method_class: Arc<str>,
  pub method_name: Arc<str>,
  pub method_desc: Arc<str>,
}

impl CachedMethodCode {
  /// None: the method has no bytecode.
  pub(crate) fn of(method: &methods::MethodInfo) -> Option<Self> {
    let code = method.get_code()?;
    let bytes = code.get_code_vec().clone();
    // SAFETY: the holder outlives its method.
    let class = unsafe { &*method.holder() }.get_name_arc().clone();
    Some(CachedMethodCode {
      code_ptr: bytes.as_ptr(), code_len: bytes.len(), code: bytes,
      max_locals: code.get_max_locals(), max_stack: code.get_max_stack(),
      is_synchronized: method.is_synchronized(), is_static: method.is_static(),
      class_ptr: method.holder(), method_ptr: method,
      may_be_intrinsic: crate::runtime::jvm::JavaThread::virtual_intrinsic_candidate(&class, method.get_name(), method.get_descriptor()),
      method_class: class,
      method_name: method.name_symbol().clone(), method_desc: method.descriptor_symbol().clone(),
    })
  }
}

unsafe impl Send for CachedMethodCode {}
unsafe impl Sync for CachedMethodCode {}

use crate::{
  class_loader::{attributes, constant_pool, fields, interfaces, methods, symbols},
  runtime::types::Slot,
  utils::*,
};

use super::fields::FieldInfo;

/// Whether an array klass name denotes reference elements. `[L...;` and `[[...`
/// (object / nested-array elements) are references; `[I`, `[J`, `[B`, ... are
/// primitive arrays. Non-array names return false. Mirrors HotSpot's
/// objArrayKlass-vs-typeArrayKlass distinction used by the GC.
pub(crate) fn array_name_element_is_ref(name: &str) -> bool {
  let b = name.as_bytes();
  b.len() >= 2 && b[0] == b'[' && (b[1] == b'L' || b[1] == b'[')
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct MethodHandleResolved {
  ref_kind: ju1,
  class_name: String,  // metafactory class
  method_name: String, // metafactory method
  method_type: String, // metafactory method descriptor
}

impl fmt::Display for MethodHandleResolved {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{:#?}", self)
  }
}

impl MethodHandleResolved {
  pub(crate) fn get_ref_kind(&self) -> ju1 {
    self.ref_kind
  }

  pub(crate) fn get_classname(&self) -> &str {
    &self.class_name
  }

  pub(crate) fn get_method_name(&self) -> &str {
    &self.method_name
  }

  pub(crate) fn get_method_type(&self) -> &str {
    &self.method_type
  }
}

/// JVMS 5.4.3: a reference that can't be resolved fails with the same error each time.
#[derive(Debug)]
pub struct ResolutionError { pub(crate) class: String, pub(crate) message: Option<String> }

/// A linked invokedynamic call site (ResolvedIndyEntry): it calls the adapter with its
/// arguments and the appendix behind them.
#[derive(Debug)]
pub struct ResolvedCallSite {
  pub(crate) appendix: ju4,
  /// Without the appendix.
  pub(crate) arg_slots: usize,
  /// Of the adapter.
  pub(crate) code: CachedMethodCode,
}

/// How linking a call site ended. Compiled code reads this.
#[derive(Debug)]
#[repr(C, u64)]
pub enum CallSiteLink { Linked(ResolvedCallSite), Failed(ResolutionError) }

impl CallSiteLink {
  /// Where the call site is, behind the tag, which is 0.
  #[cfg(jit)]
  pub(crate) const LINKED_OFFSET: usize = std::mem::size_of::<u64>();
  pub(crate) fn linked(&self) -> Option<&ResolvedCallSite> { match self { Self::Linked(site) => Some(site), Self::Failed(_) => None } }
}
const _: () = assert!(std::mem::align_of::<ResolvedCallSite>() == std::mem::align_of::<u64>());

#[derive(Debug)]
#[allow(dead_code)]
pub struct ClassFile {
  magic: ju4,
  minor_version: ju2,
  major_version: ju2,
  pub(crate) constant_pool: constant_pool::ConstantPool,
  access_flags: ju2,
  this_class: ju2,
  super_class: ju2,
  interfaces: interfaces::Interfaces,
  // contains static and non static fields (non static due to reflection purposes)
  fields: fields::Fields,
  methods: methods::Methods,
  attributes: attributes::Attributes,

  is_init: std::sync::atomic::AtomicBool,
  is_fully_init: std::sync::atomic::AtomicBool,
  /// Thread-id of the thread currently running <clinit>, encoded as u64.
  /// 0 = no thread is initializing. Used to detect recursive entry from the
  /// same thread (allowed by JLS §5.5; HotSpot handles via thread-state check).
  init_owner_tid: std::sync::atomic::AtomicU64,
  /// InstanceKlass::_nest_host, once it is known. Hidden classes get it from their lookup class.
  pub(crate) nest_host: std::sync::atomic::AtomicPtr<ClassFile>,
  /// Defined by Lookup.defineHiddenClass (HotSpot InstanceKlass::is_hidden).
  pub(crate) is_hidden_class: bool,
  // use to get field info given a index in the constan pool
  static_field_names: Vec<Arc<str>>,
  static_field_values: Vec<Slot>,
  /// true for each static slot whose type is a reference (L... or [...).
  pub static_field_is_ref: Vec<bool>,

  this_class_name: String,
  /// Cached `Arc<str>` of `this_class_name`, shared with the loader's string
  /// pool. Frame push and invoke_target_ptr need an `Arc<str>` class name;
  /// cloning this (a refcount bump) avoids the per-call `intern()` DashMap +
  /// SipHash lookup the profiler flagged on the MethodHandle hot path.
  this_class_name_arc: Arc<str>,
  /// HotSpot Klass::_kind analog: true iff this is an ARRAY klass (name starts
  /// with '['). The faithful array/object discriminator once arrays carry a klass
  /// in their Oop — a single bool load off the (already-in-hand) klass ptr, vs a
  /// name-string scan. Set once at construction.
  pub(crate) is_array_klass: bool,
  /// For an ARRAY klass: true iff its elements are references (name `[L...;` or
  /// `[[...`), false for a primitive array (`[I`, `[J`, `[B`, ...). The GC mark
  /// phase scans an array's elements ONLY when this is true — 1:1 with HotSpot's
  /// `objArrayKlass` (scanned) vs `typeArrayKlass` (never scanned). Meaningless
  /// (false) for non-array klasses.
  pub(crate) array_element_is_ref: bool,
  /// For an ARRAY klass: its element type and size (layout helper). Meaningless
  /// (Ref) for other klasses.
  pub(crate) array_elem: crate::runtime::types::ElemType,
  /// For an object-array klass: its element klass (HotSpot
  /// ObjArrayKlass::_element_klass). Resolved once by
  /// ClassLoader::array_element_klass; null until then and for every other klass.
  pub(crate) element_klass: std::sync::atomic::AtomicPtr<ClassFile>,
  /// The one-dimension-higher array klass whose elements are this klass
  /// (HotSpot InstanceKlass::_array_klasses / ArrayKlass::_higher_dimension).
  /// Resolved once by ClassLoader::array_klass_of; null until then.
  pub(crate) array_klass: std::sync::atomic::AtomicPtr<ClassFile>,
  super_class_name: String,
  /// The superclass, once it was asked for (HotSpot Klass::_super).
  pub(crate) super_klass: std::sync::atomic::AtomicPtr<ClassFile>,
  raw_annotations: Option<Vec<u8>>,

  // Like HotSpot's _resolved_klasses: Klass* per CP Class entry
  resolved_klasses: crate::runtime::concurrent_map::ResolutionTable<std::sync::atomic::AtomicPtr<ClassFile>>,
  // Like HotSpot's _resolved_references: obj_ref per CP String entry (ldc String cache)
  pub resolved_references: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<ju4>>,

  /// The constant of each invokedynamic instruction (Methods::number_call_sites).
  call_sites: Vec<ju2>,
  /// Linked call sites, by the same numbers (HotSpot's ResolvedIndyEntry).
  pub resolved_indy: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<CallSiteLink>>,
  // Resolved virtual/interface calls: indexed by cp_index (like HotSpot's ResolvedMethodEntry[])
  pub resolved_virtuals: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<ResolvedVirtual>>,
  // Resolved field entries: indexed by cp_index
  pub resolved_fields: crate::runtime::concurrent_map::ResolutionTable<FieldEntryCell>,
  // Resolved static field entries: indexed by cp_index
  pub resolved_statics: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<ResolvedStaticEntry>>,
  // Resolved method entries: indexed by cp_index
  pub resolved_methods: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<ResolvedMethod>>,
  // Resolved checkcast/instanceof target class NAME per CP Class index. Caches
  // the resolved target descriptor (e.g. "[B", "java/lang/String") so the slow
  // checkcast path skips resolve_index + the CpInfo clone on repeat calls. Used
  // mainly for ARRAY targets ("[B" etc.), which resolved_klasses deliberately
  // doesn't cache (it stores *const ClassFile for plain classes only) — and an
  // array checkcast is on the hot path of EVERY string concat (the makeConcat
  // LambdaForm casts the result byte[] → "[B").
  pub resolved_cast_names: crate::runtime::concurrent_map::ResolutionTable<crate::runtime::concurrent_map::AtomicOption<Arc<str>>>,
  // Vtable: virtual method dispatch table, built at class link time
  pub vtable: Vec<VTableEntry>,
  /// Interface dispatch table (HotSpot klassItable), built with the vtable.
  pub itable: Vec<ItableEntry>,
  /// Set (Release) once `vtable`/`itable` are complete; they are written
  /// exactly once, under the loader's load_lock, before this flag (HotSpot:
  /// vtable/itable initialized during linking, published by the linked state).
  pub vtable_built: std::sync::atomic::AtomicBool,
  /// The same tables for compiled code.
  #[cfg(jit)]
  pub(crate) dispatch: crate::compiler::runtime::dispatch::DispatchTables,
  /// The classes above and below it.
  #[cfg(jit)]
  pub(crate) hierarchy: crate::compiler::dependencies::Hierarchy,
  /// Computed once, before the first instance (ClassLoader::field_layout).
  field_layout: std::sync::OnceLock<FieldLayout>,
  /// InstanceKlass::has_finalizer: its finalizer, or the one it inherits, isn't empty. Set
  /// with the layout.
  pub(crate) has_finalizer: std::sync::atomic::AtomicBool,
  /// The reference maps of its interpreted frames (HotSpot InstanceKlass::_oop_map_cache).
  oop_map_cache: std::sync::OnceLock<Box<crate::runtime::oopmap::cache::OopMapCache>>,
  /// Instance byte size INCLUDING all ancestors — the size component of
  /// HotSpot's `_layout_helper` (oops/klass.hpp). Set once at init; -1 =
  /// not yet computed. Replaces the former global mutex-guarded
  /// ancestor-size memo: a field load, no lock, no string hashing.

  // ── Subtype-check structures, 1:1 with HotSpot oops/klass.hpp ──
  // Built once at init (build_supers), then read-only except the one-slot
  // cache.
  /// `_primary_supers[depth]` display: the linear class chain
  /// [Object, …, self], capped at PRIMARY_SUPER_LIMIT (8). Index i holds the
  /// supertype at depth i; null past this class's depth. A subtype check
  /// against a primary target is `this.primary_supers[target.super_depth] ==
  /// target` — a single indexed compare, no scan, no lock.
  pub primary_supers: [*const ClassFile; PRIMARY_SUPER_LIMIT],
  /// `super_depth`: number of primary supers (0..=PRIMARY_SUPER_LIMIT).
  /// == PRIMARY_SUPER_LIMIT for interfaces and overflow (forces the
  /// secondary path). u8::MAX = not yet built.
  pub super_depth: std::sync::atomic::AtomicU8,
  /// `_secondary_supers`: all transitive interfaces + overflow primaries —
  /// the scan list for the secondary (interface/deep) path. Set once.
  pub secondary_supers: Vec<*const ClassFile>,
  /// `_secondary_super_cache`: last-observed positive secondary match.
  /// Lock-free one-slot cache (positives only, like HotSpot).
  pub secondary_super_cache: std::sync::atomic::AtomicPtr<ClassFile>,

  // ── JFR per-class metadata (1:1 with HotSpot's JfrTraceIdExtension on Klass) ──
  // HotSpot stashes the JFR trace-id and EventConfiguration ON the Klass, not in
  // a side table keyed by the Class mirror. We do the same: a moving GC never
  // relocates a ClassFile (Box-pinned, Metaspace analog), so these need no
  // rehash. The config is an oop → it is a GC root, enumerated by this class's
  // own `oops_do` (D2). Replaces the former global oop-address-keyed
  // jfr_type_id_registry / jfr_configuration_registry (an unrehashed movable-oop
  // table = latent moving-GC bug).
  /// JfrTraceId for this class. 0 = unassigned (assigned monotonically at first
  /// getTypeId). Scalar → trivially move-stable.
  pub jfr_type_id: std::sync::atomic::AtomicI64,
  /// EventConfiguration oop for this class (0 = none). A heap REFERENCE — rooted
  /// via `ClassFile::oops_do` so the evacuator updates it on a move. `ju4` = u64.
  pub jfr_config_ref: std::sync::atomic::AtomicU64,
  /// ClassLoaderData::_modified_oops, per class: a reference was stored in a slot
  /// `oops_do` enumerates since the last collection, or one there still points
  /// into the young generation. A young collection skips the other classes, so
  /// every such store calls `record_modified_oops`.
  pub(crate) modified_oops: std::sync::atomic::AtomicBool,
  /// The java.lang.Class mirror of this class (HotSpot Klass::_java_mirror),
  /// 0 until the mirror is created. A heap reference rooted via `oops_do`.
  pub java_mirror: std::sync::atomic::AtomicU64,
}

/// Held while the VM adds a field to a class, and by a compiler thread that looks
/// for one.
pub(crate) static ADDED_FIELDS: parking_lot::RwLock<()> = parking_lot::const_rwlock(());

/// HotSpot's `_primary_super_limit` (oops/klass.hpp:90).
pub const PRIMARY_SUPER_LIMIT: usize = 8;

impl fmt::Display for ClassFile {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    writeln!(f, "{}", self.constant_pool)
  }
}

/// A class whose initializer is done: only `ClassFile::initialized` makes one. A
/// resolved class needn't be, as only some bytecodes initialize it.
#[derive(Copy, Clone)]
pub(crate) struct InitializedClass<'a>(&'a ClassFile);

impl std::ops::Deref for InitializedClass<'_> {
  type Target = ClassFile;
  fn deref(&self) -> &ClassFile { self.0 }
}

impl ClassFile {
  /// What it has outside of the class space, as it is after parsing: what HotSpot has in the rest of the metaspace.
  pub(crate) fn metadata_size(&self) -> usize {
    self.constant_pool.metadata_size() + self.fields.metadata_size() + self.methods.metadata_size() + self.attributes.metadata_size()
      + size_of_val(&self.get_interfaces_arc()[..])
  }

  /// InstanceKlass::mask_for: the references of an interpreted frame of a method of this class.
  pub(crate) fn mask_for(&self, method: &methods::MethodInfo, at: crate::runtime::oopmap::cache::StoppedAt) -> Option<Arc<crate::runtime::oopmap::interp::OopMapAtBci>> {
    self.oop_map_cache.get_or_init(|| Box::new(crate::runtime::oopmap::cache::OopMapCache::new())).lookup(self, method, at)
  }

  // ── JFR per-class metadata (see the struct fields). Stored ON the ClassFile (Metaspace analog, never moved), replacing
  //    the former global oop-address-keyed jfr_*_registry side tables. ──

  /// Get-or-assign this class's JFR trace id (monotonic, non-zero, `<< 16` to
  /// leave low bits clear — matches HotSpot's `(counter << TRACE_ID_SHIFT)`).
  /// Idempotent: the first caller assigns, all others read the same id.
  pub fn jfr_type_id_or_assign(&self) -> i64 {
    use std::sync::atomic::Ordering;
    let cur = self.jfr_type_id.load(Ordering::Relaxed);
    if cur != 0 { return cur; }
    // Draw from the SINGLE shared JFR id counter (see jfr_next_type_id): the
    // by-name id source uses the same one, so a class id and a named-type id can
    // never collide in JFR's type map (two counters both starting at 1 handed out
    // identical ids — a named built-in type aliased a distinct annotation class,
    // so JFR looked up that type's `classLoader` field on the annotation proxy and
    // threw NoSuchMethodException → InternalError at ChunkGenerationEvent.<clinit>).
    let fresh = crate::native::native_args::jfr_next_type_id();
    // CAS so two racing assigns agree on one id.
    match self.jfr_type_id.compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire) {
      Ok(_) => fresh,
      Err(winner) => winner, // another thread assigned first; use theirs
    }
  }

  #[inline(always)]
  pub fn record_modified_oops(&self) { self.set_modified_oops(true) }
  #[inline(always)]
  pub fn set_modified_oops(&self, modified: bool) {
    self.modified_oops.store(modified, std::sync::atomic::Ordering::Relaxed);
  }
  #[inline(always)]
  pub fn has_modified_oops(&self) -> bool {
    self.modified_oops.load(std::sync::atomic::Ordering::Relaxed)
  }

  /// Cache the reference resolved for the constant at `index`; the first one
  /// stays (ConstantPool::set_resolved_reference_at).
  pub fn set_resolved_reference(&self, index: usize, value: ju4) {
    self.record_modified_oops();
    self.resolved_references.cell(index).set(value);
  }

  /// Klass::set_java_mirror.
  pub fn set_java_mirror(&self, mirror: ju4) {
    self.record_modified_oops();
    self.java_mirror.store(mirror, std::sync::atomic::Ordering::Release);
  }

  /// Store (or clear, cfg_ref==0) this class's EventConfiguration oop. The oop is
  /// a GC root via Heap::collect_heap_roots, so a move updates it in place.
  pub fn jfr_set_config(&self, cfg_ref: ju4) {
    self.record_modified_oops();
    self.jfr_config_ref.store(cfg_ref, std::sync::atomic::Ordering::Release);
  }

  /// Read this class's EventConfiguration oop (0 = none).
  pub fn jfr_get_config(&self) -> ju4 {
    self.jfr_config_ref.load(std::sync::atomic::Ordering::Acquire)
  }

  /// Push the slot ADDRESS of every oop this class holds as a GC root — the
  /// class-metadata analog of HotSpot's `ClassLoaderData::oops_do` (which walks
  /// the CLD's handle list) + `InstanceKlass::oop_maps` for statics. Co-locating
  /// "which ClassFile fields hold oops" WITH ClassFile (D2) means a newly-added
  /// oop-bearing field is rooted by editing THIS method, not a distant loop in
  /// Heap::collect_heap_roots — the enumeration can't drift out of sync with the
  /// struct. The collector rewrites each slot in place on a move.
  ///
  /// The four oop sources (exhaustive — every other ClassFile field is a klass
  /// pointer, scalar, or Arc<str>, never an oop; audited against the struct def):
  ///   1. static fields (static_field_values)
  ///   2. resolved_references (ldc String / MethodType / MethodHandle cache)
  ///   3. resolved_indy (the appendix of each linked call site)
  ///   4. jfr_config_ref (per-class EventConfiguration oop)
  ///
  /// A ClassFile is Box-pinned (never moves — Metaspace analog), so &self's slot
  /// addresses are stable; we take &self (not &mut) and cast through the atomics'
  /// stable backing addresses.
  pub fn oops_do(&self, roots: &mut Vec<*mut ju4>) {
    // 1. Static fields of reference type.
    for (slot, &is_ref) in self.static_field_values.iter().zip(&self.static_field_is_ref) {
      if is_ref && slot.0 != 0 {
        roots.push(&slot.0 as *const u64 as *mut u64);
      }
    }
    // 2. Resolved references (ldc cache).
    for entry in self.resolved_references.iter() {
      if let Some(val) = entry.get() {
        if *val != 0 {
          roots.push(val as *const u64 as *mut u64);
        }
      }
    }
    // 3. The appendix of linked invokedynamic call sites.
    for site in self.resolved_indy.iter().filter_map(|entry| entry.get()?.linked()) {
      if site.appendix != 0 { roots.push(&raw const site.appendix as *mut u64); }
    }
    // 4. JFR EventConfiguration oop.
    let jfr = self.jfr_config_ref.as_ptr();
    if unsafe { *jfr } != 0 {
      roots.push(jfr);
    }
    // 5. java_mirror.
    let mirror = self.java_mirror.as_ptr();
    if unsafe { *mirror } != 0 {
      roots.push(mirror);
    }
  }
  /// The class's java.lang.Class mirror (HotSpot Klass::java_mirror), 0 if
  /// not yet created.
  #[inline(always)]
  pub fn java_mirror(&self) -> ju4 {
    self.java_mirror.load(std::sync::atomic::Ordering::Acquire)
  }

  pub fn parse(file_path: String) -> Result<Self> {
    debug!("=================================================================");

    debug!("[-] Parsing {:?}", file_path);

    let path = Path::new(&file_path);

    if !path.exists() {
      return Err(eyre!("ClassNotFoundException: {}", file_path));
    }

    let data: Vec<u8> = fs::read(file_path)?;

    ClassFile::parse_from_bytes(&data, None)
  }

  /// ClassFileParser::parse_stream. `name`: of the class that is asked for, if there is one.
  /// A class file that anyone can have written.
  pub(crate) fn parse_checked(data: &[u8], origin: super::format_check::Origin) -> Result<Self> {
    let name = origin.name;
    let findings = super::format_check::check(data, origin)?;
    let mut class = Self::parse_from_bytes(data, name)?;
    if findings.has_circular_inner_classes { class.attributes.remove_inner_classes(); }
    Ok(class)
  }

  /// One of the JDK's modules, or that is checked.
  pub(crate) fn parse_from_bytes(data: &[u8], name: Option<&str>) -> Result<Self> {
    let name = name.unwrap_or("<Unknown>");
    if data.len() < 10 { return Err(format_error("Truncated class file")); }
    let mut index = 0;
    let magic = ju4_from_bytes(get_slice(data, index, 4))?;
    if magic != 0xCAFEBABE { return Err(format_error(format!("Incompatible magic value {magic} in class file {name}"))); }

    index += 4;

    let minor_version = ju2_from_bytes(get_slice(data, index, 2))?;

    index += 2;

    let major_version = ju2_from_bytes(get_slice(data, index, 2))?;

    index += 2;

    check_version(name, major_version, minor_version)?;

    let (mut constant_pool, bytes_read) = constant_pool::ConstantPool::parse(&data[index..])?;
    constant_pool.major_version = major_version;

    index += bytes_read;

    let access_flags = ju2_from_bytes(get_slice(data, index, 2))?;

    index += 2;

    let this_class = ju2_from_bytes(get_slice(data, index, 2))?;

    index += 2;

    let super_class = ju2_from_bytes(get_slice(data, index, 2))?;

    index += 2;

    let (interfaces, bytes_read) = interfaces::Interfaces::parse(&data[index..], &constant_pool)?;

    index += bytes_read;

    let (fields, bytes_read) = fields::Fields::parse(&data[index..], &constant_pool)?;

    index += bytes_read;

    let (mut methods, bytes_read) = methods::Methods::parse(&data[index..], &constant_pool)?;

    index += bytes_read;

    let (attributes, _) = attributes::Attributes::parse(&data[index..], &constant_pool, attributes::Place::Class)?;

    // Pre-allocate with extra capacity for synthetic fields (injected by VM)
    let static_count = fields.get_fields().iter().filter(|f| f.is_static()).count();
    let mut static_field_names: Vec<Arc<str>> = Vec::with_capacity(static_count + 8);
    let mut static_field_values: Vec<Slot> = Vec::with_capacity(static_count + 8);
    let mut static_field_is_ref: Vec<bool> = Vec::with_capacity(static_count + 8);

    for field in fields.get_fields() {
      if field.is_static() {
        let field_type: &str = field.get_descriptor();
        let value = get_default_value(field_type);
        static_field_names.push(field.name_symbol().clone());
        static_field_values.push(value);
        static_field_is_ref.push(field_type.starts_with('L') || field_type.starts_with('['));
      }
    }

    let this_class_name = constant_pool.resolve_class_name(this_class)?;

    if this_class_name == "java/lang/Object" { methods.rewrite_object_init(); }

    let super_class_name = constant_pool.resolve_class_name(super_class)?;

    debug!("=================================================================");

    let this_class_name_arc: Arc<str> = Arc::from(this_class_name.as_str());
    let mut class = ClassFile {
      magic,
      major_version,
      minor_version,
      constant_pool,
      access_flags,
      this_class,
      super_class,
      interfaces,
      fields,
      methods,
      attributes,

      is_init: std::sync::atomic::AtomicBool::new(false),
      is_fully_init: std::sync::atomic::AtomicBool::new(false),
      init_owner_tid: std::sync::atomic::AtomicU64::new(0),
      nest_host: Default::default(),
      is_hidden_class: false,
      static_field_names,
      static_field_values,
      static_field_is_ref,
      is_array_klass: this_class_name.starts_with('['),
      array_element_is_ref: array_name_element_is_ref(&this_class_name),
      array_elem: crate::runtime::types::ElemType::of_array_name(&this_class_name)
        .unwrap_or(crate::runtime::types::ElemType::Ref),
      element_klass: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      array_klass: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      this_class_name,
      this_class_name_arc,
      super_class_name,
      super_klass: Default::default(),
      raw_annotations: None,
      resolved_klasses: Default::default(),
      resolved_references: Default::default(),
      call_sites: Vec::new(),
      resolved_indy: Default::default(),
      resolved_virtuals: Default::default(),
      resolved_fields: Default::default(),
      resolved_statics: Default::default(),
      resolved_methods: Default::default(),
      resolved_cast_names: Default::default(),
      vtable: Vec::new(),
      itable: Vec::new(),
      vtable_built: std::sync::atomic::AtomicBool::new(false),
      #[cfg(jit)]
      dispatch: Default::default(),
      #[cfg(jit)]
      hierarchy: Default::default(),
      field_layout: std::sync::OnceLock::new(),
      has_finalizer: std::sync::atomic::AtomicBool::new(false),
      oop_map_cache: std::sync::OnceLock::new(),
      primary_supers: [std::ptr::null(); PRIMARY_SUPER_LIMIT],
      super_depth: std::sync::atomic::AtomicU8::new(u8::MAX),
      secondary_supers: Vec::new(),
      secondary_super_cache: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      jfr_type_id: std::sync::atomic::AtomicI64::new(0),
      jfr_config_ref: std::sync::atomic::AtomicU64::new(0),
      modified_oops: std::sync::atomic::AtomicBool::new(true),
      java_mirror: std::sync::atomic::AtomicU64::new(0),
    };
    class.call_sites = class.methods.number_call_sites();
    class.resolved_indy.grow(class.call_sites.len());
    class.size_resolution_tables();
    Ok(class)
  }

  pub fn get_access_flags(&self) -> ju2 {
    self.access_flags
  }

  /// `Class.getModifiers()` value — mirrors HotSpot
  /// `InstanceKlass::compute_modifier_flags`. For a member (inner) class the
  /// modifiers come from the InnerClasses attribute's `inner_class_access_flags`
  /// (where the real `protected`/`private`/`static` live); otherwise from the
  /// top-level access flags. In both cases ACC_SUPER (0x20) is stripped and the
  /// result masked to JVM_ACC_WRITTEN_FLAGS (0x7FFF) — ACC_SUPER must NOT leak,
  /// or `Modifier.isSynchronized` (also 0x20) wrongly reports true.
  pub fn compute_modifier_flags(&self) -> i32 {
    const JVM_ACC_SUPER: u32 = 0x0020;
    const JVM_ACC_WRITTEN_FLAGS: u32 = 0x7FFF;
    let mut access = self.access_flags as u32;
    // If this class is listed as an inner class of itself, use those flags.
    if let Some(inner) = self.get_inner_classes() {
      for ic in inner.get_inner_classes() {
        if ic.get_inner_class_info_name() == super::dictionary::symbolic_name(self.get_name()) {
          access = ic.get_inner_class_access_flags() as u32;
          break;
        }
      }
    }
    ((access & !JVM_ACC_SUPER) & JVM_ACC_WRITTEN_FLAGS) as i32
  }

  pub fn create_array(array_type: String) -> Result<Self> {
    debug!("=================================================================");

    debug!("[-] Create {:?}", array_type);

    let magic = 0;

    let minor_version = 0;

    let major_version = 0;

    let constant_pool = constant_pool::ConstantPool::empty();

    let access_flags = 0;

    let this_class = 0;

    let super_class = 0;

    let mut interfaces = interfaces::Interfaces::empty();

    interfaces.add_interface("java/lang/Cloneable".to_string());

    interfaces.add_interface("java/io/Serializable".to_string());

    let fields = fields::Fields::empty();

    let methods = methods::Methods::empty();

    let attributes = attributes::Attributes::empty();

    let static_field_names: Vec<Arc<str>> = Vec::new();
    let static_field_values: Vec<Slot> = Vec::with_capacity(8);

    let this_class_name = array_type;

    let super_class_name = "java/lang/Object".to_string();

    debug!("=================================================================");

    let this_class_name_arc: Arc<str> = Arc::from(this_class_name.as_str());
    let mut class = ClassFile {
      magic,
      major_version,
      minor_version,
      constant_pool,
      access_flags,
      this_class,
      super_class,
      interfaces,
      fields,
      methods,
      attributes,

      is_init: std::sync::atomic::AtomicBool::new(false),
      is_fully_init: std::sync::atomic::AtomicBool::new(false),
      init_owner_tid: std::sync::atomic::AtomicU64::new(0),
      nest_host: Default::default(),
      is_hidden_class: false,
      static_field_names,
      static_field_values,
      static_field_is_ref: Vec::new(),
      is_array_klass: this_class_name.starts_with('['),
      array_element_is_ref: array_name_element_is_ref(&this_class_name),
      array_elem: crate::runtime::types::ElemType::of_array_name(&this_class_name)
        .unwrap_or(crate::runtime::types::ElemType::Ref),
      element_klass: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      array_klass: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      this_class_name,
      this_class_name_arc,
      super_class_name,
      super_klass: Default::default(),
      raw_annotations: None,
      resolved_klasses: Default::default(),
      resolved_references: Default::default(),
      call_sites: Vec::new(),
      resolved_indy: Default::default(),
      resolved_virtuals: Default::default(),
      resolved_fields: Default::default(),
      resolved_statics: Default::default(),
      resolved_methods: Default::default(),
      resolved_cast_names: Default::default(),
      vtable: Vec::new(),
      itable: Vec::new(),
      vtable_built: std::sync::atomic::AtomicBool::new(false),
      #[cfg(jit)]
      dispatch: Default::default(),
      #[cfg(jit)]
      hierarchy: Default::default(),
      field_layout: std::sync::OnceLock::new(),
      has_finalizer: std::sync::atomic::AtomicBool::new(false),
      oop_map_cache: std::sync::OnceLock::new(),
      primary_supers: [std::ptr::null(); PRIMARY_SUPER_LIMIT],
      super_depth: std::sync::atomic::AtomicU8::new(u8::MAX),
      secondary_supers: Vec::new(),
      secondary_super_cache: std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()),
      jfr_type_id: std::sync::atomic::AtomicI64::new(0),
      jfr_config_ref: std::sync::atomic::AtomicU64::new(0),
      modified_oops: std::sync::atomic::AtomicBool::new(true),
      java_mirror: std::sync::atomic::AtomicU64::new(0),
    };
    class.call_sites = class.methods.number_call_sites();
    class.resolved_indy.grow(class.call_sites.len());
    class.size_resolution_tables();
    Ok(class)
  }

  pub fn get_init(&self) -> bool {
    self.is_init.load(std::sync::atomic::Ordering::Acquire)
  }

  /// Attempt to claim initialization. Returns true if THIS thread won the race.
  /// Like HotSpot InstanceKlass::initialize(): CAS prevents double-init.
  /// Also records the calling thread as the init owner so recursive entry from
  /// the same thread can be detected and allowed (JLS §5.5).
  pub fn try_claim_init(&self) -> bool {
    let won = self.is_init.compare_exchange(
      false, true,
      std::sync::atomic::Ordering::AcqRel,
      std::sync::atomic::Ordering::Acquire,
    ).is_ok();
    if won {
      self.init_owner_tid.store(current_tid_u64(), std::sync::atomic::Ordering::Release);
    }
    won
  }

  /// Returns true if the calling thread is the one currently running <clinit>
  /// for this class (recursive entry — must be allowed without deadlocking).
  pub fn is_init_owner(&self) -> bool {
    let owner = self.init_owner_tid.load(std::sync::atomic::Ordering::Acquire);
    owner != 0 && owner == current_tid_u64()
  }

  pub fn init(&self) {
    self.is_init.store(true, std::sync::atomic::Ordering::Release);
  }

  pub fn is_fully_initialized(&self) -> bool {
    self.is_fully_init.load(std::sync::atomic::Ordering::Acquire)
  }

  /// The class as one whose initializer is done, if it is.
  pub(crate) fn initialized(&self) -> Option<InitializedClass<'_>> {
    self.is_fully_initialized().then_some(InitializedClass(self))
  }

  pub fn mark_fully_initialized(&self) {
    self.is_fully_init.store(true, std::sync::atomic::Ordering::Release);
  }

  pub fn uninit(&mut self) {
    self.is_init.store(false, std::sync::atomic::Ordering::Release);
    self.is_fully_init.store(false, std::sync::atomic::Ordering::Release);
  }

  pub fn get_interfaces(&self) -> &Vec<String> {
    self.interfaces.get_interfaces()
  }

  pub fn get_interfaces_arc(&self) -> std::sync::Arc<Vec<String>> {
    self.interfaces.clone_arc()
  }

  pub fn has_function(&self, method_name: &str, type_str: &str) -> bool {
    for i in 0..self.methods.len() {
      let method = self.methods.get(i);

      if method_name == method.get_name() && type_str == method.get_descriptor() {
        return true;
      }
    }

    // check parents
    false
  }

  pub fn get_fields(&self) -> &Vec<fields::FieldInfo> {
    self.fields.get_fields()
  }

  /// Unsafe/MemberName offset of a static field: its index among this
  /// class's statics, placed at `STATIC_FIELD_OFFSET_BASE + idx * 8`.
  ///
  /// The base field of a static access is the Class mirror, which ALSO has
  /// instance fields addressed by small byte offsets (0, 1, 2, ...). HotSpot
  /// keeps the two disjoint by storing statics after the mirror's instance
  /// fields (InstanceMirrorKlass::offset_of_static_fields), so an offset on a
  /// mirror names exactly one field. Raw indices collided with
  /// java.lang.Class instance byte offsets once JDK 25 grew Class's layout:
  /// the int CAS matched ForkJoinPool.poolIds' static index (36) to a Class
  /// instance field while getIntVolatile read the static, so
  /// ForkJoinPool.getAndAddPoolIds' CAS loop never succeeded.
  pub fn get_static_field_offset(&self, field_name: &str) -> Result<i64> {
    let mut idx = 0i64;
    for f in self.get_fields() {
      if !f.is_static() { continue; }
      if f.get_name() == field_name {
        return Ok(STATIC_FIELD_OFFSET_BASE + idx * 8);
      }
      idx += 1;
    }
    Err(eyre!("static field by offset not found"))
  }

  pub fn get_static_field_by_offset(&self, offset: i64) -> Result<FieldInfo> {
    let rel = offset - STATIC_FIELD_OFFSET_BASE;
    if rel >= 0 && rel % 8 == 0 {
      let target = rel / 8;
      let mut idx = 0i64;
      for f in self.get_fields() {
        if !f.is_static() { continue; }
        if idx == target {
          return Ok(f.clone());
        }
        idx += 1;
      }
    }
    Err(eyre!("static field by offset not found"))
  }

  /// Size of an instance in slots, header included (InstanceKlass::size_helper).
  /// Its layout has been computed: the class has instances.
  #[inline(always)]
  pub fn instance_slots(&self) -> usize {
    self.size_if_known().expect("instance of a class without a layout")
  }

  /// Add a JVM-injected instance field, not in the class file. A slot that holds
  /// a raw pointer or index (`vmtarget`, `vmindex`) has descriptor `J`, so that
  /// the collector does not follow it.
  pub fn add_synthetic_instance_field_typed(&mut self, field_name: &str, descriptor: &str) {
    use crate::class_loader::fields::FieldInfo;
    let _adding = ADDED_FIELDS.write();
    self.fields.put_field(FieldInfo::synthetic(field_name, descriptor, false));
  }

  /// Add a synthetic static field (JVM-injected, e.g. BMH_SPECIES)
  pub fn add_synthetic_static_field(&mut self, field_name: &str) {
    use crate::class_loader::fields::FieldInfo;
    let _adding = ADDED_FIELDS.write();
    self.fields.put_field(FieldInfo::synthetic(field_name, "Ljava/lang/Object;", true));
    self.check_static_field_can_be_added();
    self.static_field_names.push(symbols::intern(field_name));
    self.static_field_values.push(Slot::NULL);
    self.static_field_is_ref.push(true);
  }

  /// Compiled code has the addresses of static fields.
  fn check_static_field_can_be_added(&self) {
    assert!(self.static_field_values.len() < self.static_field_values.capacity(), "no room for static fields in {}", self.get_name());
  }

  pub fn get_static_field(&self, fieldname: &str) -> Result<&Slot> {
    if fieldname == "jfrTracing" {
      static JFR_FALSE: Slot = Slot::NULL;
      return Ok(&JFR_FALSE);
    }
    for (i, name) in self.static_field_names.iter().enumerate() {
      if &**name == fieldname {
        return Ok(&self.static_field_values[i]);
      }
    }
    Err(eyre!("static field not found: {:?}", fieldname))
  }

  #[inline(always)]
  pub fn get_static_field_by_idx(&self, idx: usize) -> &Slot {
    unsafe { self.static_field_values.get_unchecked(idx) }
  }

  /// Address of a static field's value; other threads may be using it.
  #[inline(always)]
  pub fn static_field_addr(&self, idx: usize) -> *const std::sync::atomic::AtomicU64 {
    debug_assert!(idx < self.static_field_values.len());
    unsafe { self.static_field_values.as_ptr().add(idx) as *const std::sync::atomic::AtomicU64 }
  }

  #[inline(always)]
  pub fn put_static_field_by_idx(&mut self, idx: usize, value: Slot) {
    self.record_modified_oops();
    unsafe { *self.static_field_values.get_unchecked_mut(idx) = value; }
  }


  pub fn static_field_index(&self, fieldname: &str) -> Option<usize> {
    self.static_field_names.iter().position(|n| &**n == fieldname)
  }

  pub fn _get_method_by_name_index(&self, index: ju2) -> Option<&methods::MethodInfo> {
    self.methods._get_by_name_index(index)
  }

  pub(crate) fn this_class_index(&self) -> ju2 { self.this_class }

  pub fn resolve_index(&self, index: ju2) -> Result<constant_pool::CpInfo> {
    self.constant_pool.resolve_index(index)
  }

  /// CONSTANT_Dynamic → (bootstrap_method_attr_index, name, field descriptor).
  /// HotSpot fast_aldc: the value of an already-resolved reference-producing
  /// ldc (String, MethodHandle, MethodType, reference-typed CONSTANT_Dynamic)
  /// straight from resolved_references. None if not resolved yet or not such
  /// a constant.
  #[inline(always)]
  pub(crate) fn ldc_resolved_reference(&self, index: usize) -> Option<ju4> {
    let tag = *self.constant_pool.tags.get(index)?;
    let is_ref = match tag {
      8 | 15 | 16 => true,
      17 => self.constant_pool.is_reference_dynamic(index),
      _ => false,
    };
    if !is_ref { return None; }
    self.resolved_references.get(index)?.get().copied()
  }

  /// ConstantPool::resolved_klass_at, if the entry is resolved.
  #[inline(always)]
  pub(crate) fn resolved_klass(&self, index: usize) -> Option<*const ClassFile> {
    let k = self.resolved_klasses.get(index)?.load(std::sync::atomic::Ordering::Acquire);
    (!k.is_null()).then_some(k as *const _)
  }
  pub(crate) fn set_resolved_klass(&self, index: usize, klass: *const ClassFile) {
    if index < self.resolved_klasses.len() {
      self.resolved_klasses.cell(index).store(klass as *mut _, std::sync::atomic::Ordering::Release);
    }
  }

  /// The instance fields, once they are laid out.
  #[inline(always)]
  pub(crate) fn field_layout_if_built(&self) -> Option<&FieldLayout> { self.field_layout.get() }
  /// The instance fields of a class with instances. An array has none.
  #[inline(always)]
  pub fn field_layout(&self) -> &FieldLayout {
    static NONE: FieldLayout = FieldLayout { entries: vec![], size: crate::runtime::arena::INSTANCE_HEADER_SLOTS, oop_offsets: vec![], reference: None };
    self.field_layout.get().unwrap_or(&NONE)
  }
  pub(crate) fn set_field_layout(&self, layout: FieldLayout) { let _ = self.field_layout.set(layout); }
  /// ClassFileParser::parse_methods and set_precomputed_flags: what `has_finalizer` becomes.
  pub(crate) fn needs_finalizer(&self, superclass: Option<&ClassFile>) -> bool {
    let own = self.methods.get_methods().iter().find(|m| m.get_name() == "finalize" && m.get_descriptor() == "()V");
    if !crate::runtime::arguments::arguments().finalization { return false; }
    match own {
      Some(m) => m.get_code().is_none_or(|c| c.get_code_vec()[..] != [0xb1]),
      None => superclass.is_some_and(ClassFile::has_finalizer),
    }
  }
  /// Whether the VM has to register its instances (Finalizer.register).
  #[inline(always)]
  pub(crate) fn has_finalizer(&self) -> bool { self.has_finalizer.load(std::sync::atomic::Ordering::Acquire) }
  /// FieldLayout::size, once it is known.
  #[inline(always)]
  pub(crate) fn size_if_known(&self) -> Option<usize> { self.field_layout.get().map(|l| l.size) }

  pub(crate) fn resolve_dynamic(&self, index: ju2) -> Result<(ju2, String, String)> {
    self.constant_pool.resolve_dynamic(index)
  }

  /// `resolve_name` without a copy.
  pub(crate) fn constant_pool_size(&self) -> usize { self.constant_pool.size() }
  pub(crate) fn name_at(&self, index: ju2) -> Result<&str> { self.constant_pool.name_at(index) }

  pub fn resolve_name(&self, index: ju2) -> Result<String> {
    self.constant_pool.resolve_name(index)
  }

  /// UTF-16 form of a Utf8 CP entry, preserving lone surrogates (String `ldc`).
  pub fn resolve_name_utf16(&self, index: ju2) -> Result<Vec<u16>> {
    self.constant_pool.resolve_name_utf16(index)
  }

  pub fn resolve_string_from_cp(&self, index: ju2) -> Result<String> {
    let entry = self.constant_pool.resolve_index(index)?;
    match entry.get_info() {
      constant_pool::CpInfoInfoEnum::String(s) => self.constant_pool.resolve_name(s.get_string_index()),
      _ => self.constant_pool.resolve_name(index),
    }
  }

  pub fn get_cp_size(&self) -> usize {
    self.constant_pool.size()
  }

  pub fn resolve_class_name(&self, index: ju2) -> Result<String> {
    self.constant_pool.resolve_class_name(index)
  }

  pub fn resolve_field_ref(&self, index: ju2) -> Result<(String, String, String)> {
    self.constant_pool.resolve_field_ref(index)
  }

  pub fn resolve_method_ref(&self, index: ju2) -> Result<(String, String, String)> {
    self.constant_pool.resolve_method_ref(index)
  }

  pub fn resolve_method_handle(&self, index: ju2) -> Result<MethodHandleResolved> {
    let (ref_kind, class_name, method_name, method_type) =
      self.constant_pool.resolve_method_handle(index)?;

    Ok(MethodHandleResolved {
      ref_kind,
      class_name,
      method_name,
      method_type,
    })
  }

  pub fn resolve_method_type(&self, index: ju2) -> Result<String> {
    self.constant_pool.resolve_method_type(index)
  }

  /// The index of its bootstrap method, its name and its descriptor.
  /// The constant of a call site, which has the number in its instruction.
  pub(crate) fn call_site_constant(&self, site: usize) -> ju2 { self.call_sites[site] }

  pub(crate) fn resolve_invokedynamic(&self, index: ju2) -> Result<(ju2, String, String)> {
    self.constant_pool.resolve_invokedynamic(index)
  }

  pub fn put_static_field(&mut self, name: &str, value: Slot) -> Result<()> {
    self.record_modified_oops();
    for (i, n) in self.static_field_names.iter().enumerate() {
      if &**n == name {
        self.static_field_values[i] = value;
        return Ok(());
      }
    }
    // Field doesn't exist yet — add it (conservatively mark as ref for GC)
    let _adding = ADDED_FIELDS.write();
    self.check_static_field_can_be_added();
    self.static_field_names.push(symbols::intern(name));
    self.static_field_values.push(value);
    self.static_field_is_ref.push(true);
    Ok(())
  }

  /// Collect ConstantValue assignments (JVMS §4.7.2) for this class's static
  /// fields: (field_name, resolved_value). The JVM must apply these
  /// BEFORE <clinit>. For `static final` fields with a literal
  /// initializer and no other static init, this is the only source of the
  /// value — without it the slot stays at its default zero (observed:
  /// `static final long serialVersionUID = 17` read back as 0 via reflection,
  /// breaking ObjectStreamClass.getSerialVersionUID).
  pub fn collect_static_constant_values(
    &self,
  ) -> Vec<(String, constant_pool::ConstantValueSlot)> {
    let mut out = vec![];
    for field in self.fields.get_fields() {
      if !field.is_static() {
        continue;
      }
      if let Some(idx) = field.get_constant_value_index() {
        if let Ok(val) = self.constant_pool.resolve_constant_value(idx) {
          out.push((field.get_name().to_string(), val));
        }
      }
    }
    out
  }

  pub fn new_field(&mut self, name: &str, descriptor: &str) -> Result<()> {
    // TODO: set proper access flags
    let field = fields::FieldInfo::new(0, name, descriptor);

    self.fields.put_field(field);

    Ok(())
  }

  /// itable selection (HotSpot klassItable::method_for_itable_index): the
  /// vtable slot implementing `r` in this class, if any.
  #[inline]
  pub fn itable_slot(&self, r: ItableRef) -> Option<usize> {
    for e in &self.itable {
      if std::ptr::eq(e.iface, r.iface) {
        let s = *e.slots.get(r.index as usize)?;
        return if s >= 0 { Some(s as usize) } else { None };
      }
    }
    None
  }

  pub fn get_methods(&self) -> &[Box<methods::MethodInfo>] {
    self.methods.get_methods()
  }

  /// Access the Methods table (for `method_ptr` — stable Method* resolution).
  pub fn methods_ref(&self) -> &methods::Methods {
    &self.methods
  }

  pub fn get_constant_pool_mut(&mut self) -> &mut constant_pool::ConstantPool {
    &mut self.constant_pool
  }

  /// The method with this `MethodInfo::idnum`.
  pub(crate) fn method_with_idnum(&self, idnum: u16) -> *const methods::MethodInfo {
    self.methods.method_ptr(idnum as usize)
  }

  pub fn add_method(&mut self, method: methods::MethodInfo) {
    self.methods.add_method(method);
    self.link_method_holders();
  }

  /// Point every method's `holder` back-pointer at this ClassFile. Must be
  /// called once the ClassFile is at its final (Box-pinned) address — i.e.
  /// after it's been pushed into the loader's `classes` vec. Idempotent.
  /// `self` is already behind the pinned Box, so `self as *const _` is the
  /// stable holder address.
  pub fn link_method_holders(&mut self) {
    let holder = self as *const ClassFile;
    self.methods.set_holders(holder, self.is_hidden_class);
  }

  /// Apply HotSpot's JfrEventClassTransformer pre-pend to `<clinit>`.
  /// Mirrors `insert_clinit_method` in
  /// `src/hotspot/share/jfr/instrumentation/jfrEventClassTransformer.cpp`:
  /// inject `ldc_w <ThisClass>; invokestatic FlightRecorder.register(Class)V;
  /// nop; nop` (8 bytes) before the original `<clinit>` body. Without this,
  /// `EventType.getEventType(this.class)` calls inside `<clinit>` fail because
  /// no EventConfiguration has been registered yet.
  ///
  /// Caller must guarantee this class transitively extends
  /// `jdk/internal/event/Event` (and isn't itself `jdk.jfr.Event` or its
  /// abstract supertype) — the loader makes this decision.
  pub fn apply_jfr_event_clinit_transform(&mut self) -> Result<()> {
    // Append CP entries: 3 Utf8, 1 Class, 1 NameAndType, 1 Methodref. 6 entries total.
    let utf8_fr = self.constant_pool.append_utf8("jdk/jfr/FlightRecorder");
    let utf8_register = self.constant_pool.append_utf8("register");
    let utf8_desc = self.constant_pool.append_utf8("(Ljava/lang/Class;)V");
    let class_fr = self.constant_pool.append_class(utf8_fr);
    let nat = self.constant_pool.append_name_and_type(utf8_register, utf8_desc);
    let methodref = self.constant_pool.append_methodref(class_fr, nat);

    // Build the 8-byte prefix: ldc_w <this_class>; invokestatic <methodref>; nop; nop
    let this_class = self.this_class;
    let prefix: Vec<u8> = vec![
      0x13, // ldc_w
      (this_class >> 8) as u8, this_class as u8,
      0xb8, // invokestatic
      (methodref >> 8) as u8, methodref as u8,
      0x00, // nop
      0x00, // nop (matches HotSpot's 2-byte padding when prepending)
    ];

    // Find or create <clinit>.
    if let Some(clinit) = self.methods.find_mut_by_name("<clinit>") {
      let code = clinit.get_code_mut().ok_or_else(|| eyre!("<clinit> has no Code attribute"))?;
      code.prepend_code(&prefix, 1);
    } else {
      // No <clinit> — synthesize one that just runs the register call and returns.
      // ldc_w + invokestatic + return = 7 bytes.
      let bytes = vec![
        0x13, (this_class >> 8) as u8, this_class as u8,
        0xb8, (methodref >> 8) as u8, methodref as u8,
        0xb1,
      ];
      let code = attributes::Code::synthetic(1, 0, bytes);
      let m = methods::MethodInfo::synthetic("<clinit>", "()V", code);
      self.add_method(m);
    }

    self.size_resolution_tables();

    Ok(())
  }

  /// Give the resolution tables the size for the constant pool. Again after any entry is
  /// appended (the JFR transform of <clinit>, add_fieldref, ...): the interpreter finds
  /// nothing resolved behind the end of a table.
  pub fn size_resolution_tables(&mut self) {
    let pool = &self.constant_pool;
    // Each up to the last entry of its kinds.
    self.resolved_klasses.grow(pool.end_of(&[7]));
    self.resolved_cast_names.grow(pool.end_of(&[7]));
    self.resolved_fields.grow(pool.end_of(&[9]));
    self.resolved_statics.grow(pool.end_of(&[9]));
    self.resolved_methods.grow(pool.end_of(&[10, 11]));
    self.resolved_virtuals.grow(pool.end_of(&[10, 11]));
    // The appendix of a call through a method handle is by its Methodref.
    self.resolved_references.grow(pool.end_of(&[8, 10, 15, 16, 17]));
  }


  pub fn get_name(&self) -> &str {
    &self.this_class_name
  }

  /// Cached `Arc<str>` of the class name. Clone is a refcount bump — use this
  /// instead of `loader.intern(get_name())` on hot frame-push paths.
  pub fn get_name_arc(&self) -> &Arc<str> {
    &self.this_class_name_arc
  }

  pub fn get_major_version(&self) -> ju2 { self.major_version }
  pub fn get_minor_version(&self) -> ju2 { self.minor_version }

  /// Name a hidden class (HotSpot ClassFileParser, hidden classes): the class
  /// gets its unique mangled name AND the `this_class` constant-pool entry is
  /// re-pointed to it (`cp->klass_name_at_put(this_class_index, name)`), so
  /// every self-reference in its own code (Methodref/Fieldref whose class is
  /// this_class) resolves to this class, never to another class that happens
  /// to carry the original name (e.g. an earlier String$$StringConcat shape).
  pub fn set_hidden_name(&mut self, name: String) -> Result<()> {
    self.rename(name)?;
    self.is_hidden_class = true;
    Ok(())
  }

  /// The class and its references to itself get this name.
  pub(crate) fn rename(&mut self, name: String) -> Result<()> {
    let utf8 = self.constant_pool.append_utf8(&name);
    self.constant_pool.set_class_name_index(self.this_class, utf8)?;
    self.size_resolution_tables();
    self.set_name(name);
    Ok(())
  }

  /// ClassFileParser::mangle_hidden_class_name: `name` with the address of the class,
  /// which no other class has.
  pub(crate) fn unique_name(&self, name: &str) -> String {
    format!("{name}/{:#018x}", &raw const *self as usize)
  }

  pub fn set_name(&mut self, name: String) {
    // Keep the cached Arc<str> in sync — hidden/lambda classes are renamed
    // after parse (defineClass0, lambda_form_compiler), and get_name_arc()
    // must reflect the new name or frame pushes resolve under a stale class.
    self.this_class_name_arc = Arc::from(name.as_str());
    self.this_class_name = name;
  }

  pub(crate) fn raw_type_annotations(&self) -> Option<&[u8]> { self.attributes.raw_type_annotations() }

  pub fn get_raw_annotations(&self) -> Option<&[u8]> {
    self.raw_annotations.as_deref()
      .or_else(|| self.attributes.raw_annotations())
  }

  pub fn set_raw_annotations(&mut self, bytes: Vec<u8>) {
    self.raw_annotations = Some(bytes);
  }

  pub fn get_signature(&self) -> Option<String> {
    self.constant_pool.resolve_name(self.attributes.signature_index()?).ok()
  }

  /// Is `self` a subtype of `target`? 1:1 with HotSpot `Klass::is_subtype_of`
  /// (oops/klass.hpp): two-tier. Requires both klasses' supers built
  /// (super_depth != u8::MAX). `target_depth` is `target.super_depth`.
  ///   - target is a primary (class, depth<LIMIT): single indexed compare
  ///     `self.primary_supers[target_depth] == target`.
  ///   - target is interface/deep (depth==LIMIT): one-slot cache, else scan
  ///     `self.secondary_supers`, set the cache on a hit (positives only).
  #[inline]
  pub fn is_subtype_of(&self, target: *const ClassFile, target_depth: u8) -> bool {
    use std::sync::atomic::Ordering;
    let self_ptr = self as *const ClassFile;
    if self_ptr == target {
      return true;
    }
    if (target_depth as usize) < PRIMARY_SUPER_LIMIT {
      // Primary path: O(1) indexed compare against the display.
      return self.primary_supers[target_depth as usize] == target;
    }
    // Secondary path: interfaces / deep chains.
    if std::ptr::eq(self.secondary_super_cache.load(Ordering::Relaxed), target) {
      return true;
    }
    for &s in &self.secondary_supers {
      if s == target {
        self.secondary_super_cache
          .store(target as *mut ClassFile, Ordering::Relaxed);
        return true;
      }
    }
    false
  }

  /// `super_depth` if the supers have been built, else None (unbuilt, or
  /// another thread is still building them — see `SUPERS_BUILDING`).
  #[inline]
  pub fn super_depth_if_built(&self) -> Option<u8> {
    let d = self.super_depth.load(std::sync::atomic::Ordering::Acquire);
    if (d as usize) <= PRIMARY_SUPER_LIMIT { Some(d) } else { None }
  }

  /// Before the class is there for anybody.
  pub(crate) fn set_supers(&mut self, superclass: String, interfaces: Vec<String>) {
    self.super_class_name = superclass;
    self.interfaces = interfaces::Interfaces::of(interfaces);
  }

  pub fn get_parent_name(&self) -> &str {
    &self.super_class_name
  }

  pub fn has_parent(&self) -> bool {
    !self.super_class_name.is_empty()
  }

  pub fn get_bootstrap_methods(&self) -> &attributes::BootstrapMethods {
    self.attributes.attributes.iter().find_map(|a| match a.get_info() {
      attributes::AttributeInfoInfoEnum::BootstrapMethods(b) => Some(b),
      _ => None,
    }).expect("a class with dynamic constants has bootstrap methods")
  }

  pub fn get_bootstrap_method(&self, index: usize) -> &attributes::BootstrapMethod {
    self.get_bootstrap_methods().get(index)
  }

  pub(crate) fn is_public(&self) -> bool { self.access_flags & 0x0001 != 0 }

  pub(crate) fn is_final(&self) -> bool { self.access_flags & 0x0010 != 0 }

  /// InstanceKlass::permitted_subclasses. None: the class isn't sealed.
  pub(crate) fn permitted_subclasses(&self) -> Option<Vec<std::sync::Arc<str>>> {
    const JAVA_17: ju2 = 61;
    if self.major_version < JAVA_17 { return None; }
    let classes = self.attributes.permitted_subclasses()?;
    Some(classes.iter().filter_map(|&index| self.constant_pool.resolve_class_name(index).ok()).map(|name| name.as_str().into()).collect())
  }

  pub fn is_interface(&self) -> bool {
    self.access_flags & 0x0200 != 0
  }

  pub fn _is_enum(&self) -> bool {
    self.access_flags & 0x04000 != 0
  }

  pub fn is_abstract_class(&self) -> bool {
    self.access_flags & 0x0400 != 0
  }

  pub fn get_enclosing_method(&self) -> Option<&attributes::EnclosingMethod> {
    self.attributes.get_enclosing_method()
  }

  /// Returns the source file name (e.g. "Main.java") from the SourceFile
  /// attribute, or None if absent. Used for stack-trace formatting.
  pub fn get_source_file_name(&self) -> Option<String> {
    for attr in &self.attributes.attributes {
      if let attributes::AttributeInfoInfoEnum::SourceFile(sf) = attr.get_info() {
        return self.constant_pool.resolve_name(sf.sourcefile_index()).ok();
      }
    }
    None
  }

  pub fn get_inner_classes(&self) -> Option<&attributes::InnerClasses> {
    self.attributes.get_inner_classes()
  }

  pub fn is_record(&self) -> bool {
    self.attributes.get_record().is_some()
  }

  pub fn get_record(&self) -> Option<&attributes::Record> {
    self.attributes.get_record()
  }

  pub fn get_nest_host(&self) -> Option<&attributes::NestHost> {
    self.attributes.get_nest_host()
  }

  pub fn get_nest_members(&self) -> Option<&attributes::NestMembers> {
    self.attributes.get_nest_members()
  }
}

pub(crate) fn format_error(message: impl Into<String>) -> color_eyre::Report {
  crate::runtime::errors::JavaError { class: "java/lang/ClassFormatError", message: message.into() }.into()
}

/// ClassFileParser::verify_class_version
pub(super) fn check_version(name: &str, major: ju2, minor: ju2) -> Result<()> {
  const MIN_SUPPORTED: ju2 = 45;
  const JAVA_12: ju2 = 56;
  const PREVIEW: ju2 = 65535;
  let latest = crate::runtime::arguments::classfile_major_version();
  let version = format!("(class file version {major}.{minor})");
  let refuse = |message: String| Err(crate::runtime::errors::JavaError { class: "java/lang/UnsupportedClassVersionError", message }.into());
  if major < MIN_SUPPORTED { return refuse(format!("{name} {version} was compiled with an invalid major version")); }
  if major > latest {
    return refuse(format!("{name} has been compiled by a more recent version of the Java Runtime {version}, this version of the Java Runtime only recognizes class file versions up to {latest}.0"));
  }
  if major < JAVA_12 || minor == 0 { return Ok(()); }
  if minor != PREVIEW { return refuse(format!("{name} {version} was compiled with an invalid non-zero minor version")); }
  if major != latest {
    return refuse(format!("{name} {version} was compiled with preview features that are unsupported. This version of the Java Runtime only recognizes preview features for class file version {latest}.{PREVIEW}"));
  }
  if !crate::runtime::arguments::arguments().enable_preview {
    return refuse(format!("Preview features are not enabled for {name} {version}. Try running with '--enable-preview'"));
  }
  Ok(())
}

