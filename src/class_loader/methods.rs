use std::sync::Arc;

use color_eyre::eyre::Result;
use log::debug;

use crate::{
  class_loader::{attributes::*, constant_pool::*, symbols::intern},
  utils::*,
};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct MethodInfo {
  /// Both are interned (HotSpot Symbol*).
  name: Arc<str>,
  descriptor: Arc<str>,
  access_flags: ju2,
  name_index: ju2,
  descriptor_index: ju2,
  attributes: Attributes,

  has_code: bool,    // for performance
  code_index: usize, // for performance, index of code in `attributes`

  has_polymorphic_signature: bool, // for performance

  /// Back-pointer to the declaring ClassFile, our analogue of HotSpot's
  /// Method::_method_holder. Null until the class is linked (set by
  /// ClassFile::link_method_holders). The ClassFile is Box-pinned in the
  /// loader's `classes: Vec<ClassBox>`, so this pointer is stable.
  /// Together with each MethodInfo being individually Box-pinned, a raw
  /// `*const MethodInfo` is a self-sufficient `Method*` equivalent (yields
  /// code, flags, descriptor, AND holder).
  pub(crate) holder: *const crate::class_loader::class_file::ClassFile,

  /// Parameter slots including the receiver for an instance method (HotSpot
  /// ConstMethod::_size_of_parameters), computed from the descriptor at parse.
  size_of_parameters: u16,
  result_type: ju1,

  /// Index in the holder's method table (HotSpot Method::_method_idnum), set
  /// with `holder`.
  pub(crate) idnum: u16,
  /// @Hidden, or a method of a hidden class (HotSpot Method::is_hidden).
  hidden: bool,

  /// The linked native entry and signature handler of an ACC_NATIVE method
  /// (HotSpot Method::_native_function / _signature_handler), set on first
  /// call.
  pub(crate) native_link: crate::native::native_args::NativeLink,
  /// What the interpreter enters it with, once it is called through a vtable.
  linked_code: LinkedCode,
  #[cfg(jit)]
  pub(crate) compilation: crate::compiler::MethodState,
}

#[derive(Debug)]
struct LinkedCode(crate::runtime::concurrent_map::AtomicOption<super::class_file::CachedMethodCode>);

impl Default for LinkedCode {
  fn default() -> Self { LinkedCode(crate::runtime::concurrent_map::AtomicOption::none()) }
}

/// The copy is another method.
impl Clone for LinkedCode {
  fn clone(&self) -> Self { Self::default() }
}

// SAFETY: `holder` is a stable Box-pinned ClassFile pointer; MethodInfo is
// only shared across threads behind the loader's synchronization, same as
// the rest of the class metadata.
unsafe impl Send for MethodInfo {}
unsafe impl Sync for MethodInfo {}

impl MethodInfo {
  /// None: it has no bytecode. The method belongs to a class that the loader has.
  pub(crate) fn linked_code(&self) -> Option<&super::class_file::CachedMethodCode> {
    if self.linked_code.0.is_none() { self.linked_code.0.set(super::class_file::CachedMethodCode::of(self)?); }
    self.linked_code.0.get()
  }

  /// `linked_code`, if that was asked for before.
  #[inline(always)]
  pub(crate) fn linked_code_if_there(&self) -> Option<&super::class_file::CachedMethodCode> { self.linked_code.0.get() }

  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(MethodInfo, usize)> {
    let mut index: usize = 0;

    let access_flags: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let name_index: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let descriptor_index: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let (attributes, attributes_size) = Attributes::parse(&bytes[index..], cp, super::attributes::Place::Method)?;

    // native methods dont have code attribute but they still have a method body
    let (has_code, code_index) = 'found: {
      if (access_flags & 0x0100) != 0 {
        (true, 0)
      } else {
        for i in 0..attributes.len() {
          if let AttributeInfoInfoEnum::Code(_) = attributes.get(i).get_info() {
            break 'found (true, i);
          }
        }
        (false, 0)
      }
    };

    let (mut has_polymorphic_signature, mut hidden) = (false, false);
    for i in 0..attributes.len() {
      if let AttributeInfoInfoEnum::RuntimeVisibleAnnotations(annotations) = attributes.get(i).get_info() {
        has_polymorphic_signature = annotations.has_polymorphic_signature();
        hidden = annotations.has_annotation("Ljdk/internal/vm/annotation/Hidden;")
          || annotations.has_annotation("Ljava/lang/invoke/LambdaForm$Hidden;");
      }
    }

    index += attributes_size;

    let name = intern(cp.name_at(name_index)?);

    let descriptor = intern(cp.name_at(descriptor_index)?);
    let size_of_parameters = (crate::utils::total_param_slots(&descriptor)
      + if access_flags & 0x0008 == 0 { 1 } else { 0 }) as u16;

    let result_type = Self::result_type_of(&descriptor);

    Ok((
      MethodInfo {
        name,
        descriptor,
        access_flags,
        name_index,
        descriptor_index,
        attributes,

        has_code,
        code_index,

        has_polymorphic_signature,
        holder: std::ptr::null(),
        size_of_parameters,
        result_type,
        idnum: 0,
        hidden,
        native_link: crate::native::native_args::NativeLink::new(),
        linked_code: Default::default(),
        #[cfg(jit)]
        compilation: Default::default(),
      },
      index,
    ))
  }

  /// Checked-exception class names (the `throws` clause); empty if none.
  /// The class names of the `throws` clause (Exceptions attribute).
  pub fn get_thrown_exceptions(&self) -> Vec<String> {
    // SAFETY: the holder outlives its method.
    let Some(holder) = (unsafe { self.holder().as_ref() }) else { return vec![] };
    self.attributes.attributes.iter()
      .find_map(|a| if let AttributeInfoInfoEnum::Exceptions(ex) = a.get_info() { Some(ex.get_exception_index_table()) } else { None })
      .into_iter().flatten().filter_map(|&idx| holder.resolve_class_name(idx).ok()).collect()
  }

  /// The MethodParameters attribute, if there is one.
  pub fn parameters(&self) -> Option<&[crate::class_loader::attributes::MethodParameter]> {
    self.attributes.attributes.iter()
      .find_map(|a| if let AttributeInfoInfoEnum::MethodParameters(p) = a.get_info() { Some(p.parameters()) } else { None })
  }

  pub fn get_name(&self) -> &str {
    &self.name
  }

  pub(crate) fn name_symbol(&self) -> &Arc<str> { &self.name }
  pub(crate) fn descriptor_symbol(&self) -> &Arc<str> { &self.descriptor }

  pub fn _get_name_index(&self) -> ju2 {
    self.name_index
  }

  pub fn get_descriptor(&self) -> &str {
    &self.descriptor
  }

  pub fn get_generic_signature(&self) -> Option<&str> {
    // SAFETY: the holder outlives its method.
    unsafe { self.holder().as_ref() }?.name_at(self.attributes.signature_index()?).ok()
  }

  pub fn _get_descriptor_index(&self) -> ju2 {
    self.descriptor_index
  }

  pub fn _get_attributes(&self) -> &Attributes {
    &self.attributes
  }

  pub fn has_code(&self) -> bool {
    self.has_code
  }

  /// Declaring ClassFile (our Method::method_holder). Null if not yet linked.
  #[cfg(jit)]
  pub(crate) const HOLDER_OFFSET: usize = std::mem::offset_of!(MethodInfo, holder);
  pub fn holder(&self) -> *const crate::class_loader::class_file::ClassFile {
    self.holder
  }

  pub fn get_code(&self) -> Option<&Code> {
    // NB: a NATIVE method has `has_code == true` (set from ACC_NATIVE for
    // resolution purposes, see the constructor) but NO attributes — so guard the
    // index before indexing, or `attributes[0]` panics on an empty vec. A native
    // (or attribute-less) method genuinely has no bytecode → None.
    if self.has_code && self.code_index < self.attributes.len() {
      if let AttributeInfoInfoEnum::Code(c) = self.attributes.get(self.code_index).get_info() {
        return Some(c);
      }
    }
    None
  }

  /// Mutable access to the inner Code attribute. Used by JFR class transformer.
  pub fn get_code_mut(&mut self) -> Option<&mut Code> {
    if self.has_code && self.code_index < self.attributes.len() {
      let attr = &mut self.attributes.attributes[self.code_index];
      if let AttributeInfoInfoEnum::Code(c) = attr.get_info_mut() {
        return Some(c);
      }
    }
    None
  }

  /// First character of the result's descriptor (HotSpot ConstMethod::_result_type).
  #[inline(always)]
  pub(crate) fn result_type(&self) -> ju1 {
    self.result_type
  }

  pub(crate) fn result_type_of(descriptor: &str) -> ju1 {
    descriptor.rsplit(')').next().and_then(|d| d.bytes().next()).unwrap_or(b'V')
  }

  pub fn size_of_parameters(&self) -> usize {
    self.size_of_parameters as usize
  }

  pub fn get_access_flags(&self) -> ju2 {
    self.access_flags
  }

  pub(crate) fn raw_type_annotations(&self) -> Option<&[u8]> { self.attributes.raw_type_annotations() }

  pub fn get_raw_annotations(&self) -> Option<&[u8]> {
    self.attributes.raw_annotations()
  }

  pub fn get_raw_parameter_annotations(&self) -> Option<&[u8]> {
    self.attributes.raw_parameter_annotations()
  }

  pub fn get_annotation_default(&self) -> Option<&[u8]> {
    self.attributes.raw_annotation_default()
  }

  pub(crate) fn is_final(&self) -> bool { self.access_flags & 0x0010 != 0 }

  pub(crate) fn is_protected(&self) -> bool { self.access_flags & 0x0004 != 0 }

  pub fn is_public(&self) -> bool {
    (self.access_flags & 0x0001) != 0
  }

  /// The bytecodes, if there are any (Method::code_base).
  #[cfg(jit)]
  fn bytecodes(&self) -> &[u8] { self.get_code().map_or(&[], |c| &c.get_code_vec()[..]) }

  /// Method::is_accessor: a getter or a setter.
  #[cfg(jit)]
  pub(crate) fn is_accessor(&self) -> bool {
    let returns_value = |op: u8| (0xac..=0xb0).contains(&op);
    match *self.bytecodes() {
      // aload_0, getfield, xreturn
      [0x2a, 0xb4, _, _, r] => returns_value(r) && self.get_descriptor().starts_with("()"),
      // aload_0, xload_1, putfield, return
      [0x2a, load, 0xb5, _, _, 0xb1] => matches!(load, 0x1b | 0x1f | 0x23 | 0x27 | 0x2b),
      _ => false,
    }
  }

  /// Method::is_constant_getter: it pushes a constant and returns it.
  #[cfg(jit)]
  pub(crate) fn is_constant_getter(&self) -> bool {
    let returns = |op: u8| (0xac..=0xb1).contains(&op);
    match *self.bytecodes() {
      [push, r] => (0x01..=0x0f).contains(&push) && returns(r),
      [0x10 | 0x12, _, r] | [0x11 | 0x13 | 0x14, _, _, r] => returns(r),
      _ => false,
    }
  }

  pub fn is_native(&self) -> bool {
    (self.access_flags & 0x0100) != 0
  }

  pub fn is_static(&self) -> bool {
    (self.access_flags & 0x0008) != 0
  }

  pub fn is_private(&self) -> bool {
    (self.access_flags & 0x0002) != 0
  }

  pub fn is_abstract(&self) -> bool {
    (self.access_flags & 0x0400) != 0
  }

  /// ACC_SYNCHRONIZED (0x0020). Methods so flagged perform an implicit
  /// monitorenter on the receiver (or class object for static methods)
  /// before the body runs and a monitorexit on every exit path.
  /// JVMS §2.11.10.
  pub fn is_synchronized(&self) -> bool {
    (self.access_flags & 0x0020) != 0
  }

  pub fn has_polymorphic_signature(&self) -> bool {
    self.has_polymorphic_signature
  }

  pub fn is_caller_sensitive(&self) -> bool {
    for i in 0..self.attributes.len() {
      if let AttributeInfoInfoEnum::RuntimeVisibleAnnotations(annotations) =
        self.attributes.get(i).get_info()
      {
        return annotations.has_annotation("Ljdk/internal/reflect/CallerSensitive;");
      }
    }
    false
  }

  /// @jdk.internal.misc.ScopedMemoryAccess.Scoped (HotSpot Method::is_scoped;
  /// the privileged-class restriction is applied by the caller).
  pub fn is_scoped(&self) -> bool { self.has_annotation("Ljdk/internal/misc/ScopedMemoryAccess$Scoped;") }
  /// Method::force_inline and dont_inline
  #[cfg(jit)]
  pub(crate) fn is_force_inline(&self) -> bool { self.has_annotation("Ljdk/internal/vm/annotation/ForceInline;") }
  #[cfg(jit)]
  pub(crate) fn is_dont_inline(&self) -> bool { self.has_annotation("Ljdk/internal/vm/annotation/DontInline;") }

  /// Method::is_compiled_lambda_form
  pub(crate) fn is_compiled_lambda_form(&self) -> bool { self.has_annotation("Ljava/lang/invoke/LambdaForm$Compiled;") }

  fn has_annotation(&self, descriptor: &str) -> bool {
    (0..self.attributes.len()).any(|i| matches!(self.attributes.get(i).get_info(),
      AttributeInfoInfoEnum::RuntimeVisibleAnnotations(annotations) if annotations.has_annotation(descriptor)))
  }

  pub fn is_hidden(&self) -> bool {
    self.hidden
  }
}

#[derive(Debug)]
pub struct Methods {
  // Each MethodInfo is individually heap-pinned (Box) so a `*const MethodInfo`
  // stays valid even when `add_method` grows the Vec (holder/lambda-form
  // generation). This makes a raw method pointer a stable `vmtarget`
  // equivalent. (HotSpot likewise allocates each
  // Method individually in metaspace, not in a growable contiguous array.)
  #[allow(clippy::vec_box)] // the VM keeps pointers to them
  methods: Vec<Box<MethodInfo>>,
}

impl Methods {
  pub(crate) fn metadata_size(&self) -> usize {
    self.get_methods().iter().map(|method| size_of::<Box<MethodInfo>>() + size_of::<MethodInfo>() + method.attributes.metadata_size()).sum()
  }

  pub fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(Methods, usize)> {
    debug!("[-] Parsing Methods");
    let mut methods: Vec<Box<MethodInfo>> = vec![];

    let mut index: usize = 0;

    let methods_count: ju2 = u16::from_be_bytes(bytes[0..2].try_into().unwrap());

    debug!("    Found {:?} methods", methods_count);
    index += 2;

    for _ in 0..methods_count {
      let slice = &bytes[index..];

      let (method, size) = MethodInfo::parse(slice, cp)?;

      index += size;

      methods.push(Box::new(method));
    }

    Ok((Methods { methods }, index))
  }

  pub fn empty() -> Methods {
    Methods { methods: vec![] }
  }


  pub fn len(&self) -> usize {
    self.methods.len()
  }

  pub fn get(&self, index: usize) -> &MethodInfo {
    &self.methods[index]
  }

  pub fn get_methods(&self) -> &[Box<MethodInfo>] {
    &self.methods
  }

  pub fn _get_code_by_name_index(&self, index: ju2) -> Option<&MethodInfo> {
    for i in 0..self.methods.len() {
      if self.methods[i]._get_name_index() == index {
        return Some(&self.methods[i]);
      }
    }

    None
  }

  pub fn _get_by_name_index(&self, index: ju2) -> Option<&MethodInfo> {
    for i in 0..self.methods.len() {
      if self.methods[i]._get_name_index() == index {
        return Some(&self.methods[i]);
      }
    }

    None
  }

  /// Rewriter::rewrite_invokedynamic: each instruction is a call site of its own, also where
  /// several have the same constant. Its number goes into the two bytes that are 0 in the class
  /// file. Returns the constants.
  pub(crate) fn number_call_sites(&mut self) -> Vec<ju2> {
    let mut constants = Vec::new();
    for method in &mut self.methods {
      let Some(code) = method.get_code_mut() else { continue };
      if !code.get_code_vec().contains(&0xba) { continue; }
      let code = code.code_mut();
      for bci in crate::runtime::oopmap::bytecodes::instruction_starts(code) {
        if code[bci] != 0xba { continue; }
        let site = ju2::try_from(constants.len()).expect("65536 call sites at most");
        constants.push(ju2::from_be_bytes([code[bci + 1], code[bci + 2]]));
        code[bci + 3..bci + 5].copy_from_slice(&site.to_be_bytes());
      }
    }
    constants
  }

  /// Rewriter::rewrite_Object_init: the returns of Object's constructor register the
  /// finalizer of the new object.
  pub(crate) fn rewrite_object_init(&mut self) {
    use crate::runtime::oopmap::bytecodes::{fast, instruction_starts};
    let Some(init) = self.methods.iter_mut().find(|m| m.get_name() == "<init>") else { return };
    let index = init.code_index;
    let AttributeInfoInfoEnum::Code(code) = init.attributes.get_mut(index).get_info_mut() else { return };
    let code = code.code_mut();
    for bci in instruction_starts(code) {
      if code[bci] == 0xb1 { code[bci] = fast::RETURN_REGISTER_FINALIZER; }
    }
  }

  pub fn add_method(&mut self, method: MethodInfo) {
    self.methods.push(Box::new(method));
  }

  /// Set every method's `holder` back-pointer to `holder`. Idempotent; called
  /// after class load and after add_method so a `*const MethodInfo` is always
  /// a self-sufficient Method* (knows its declaring class).
  pub fn set_holders(&mut self, holder: *const crate::class_loader::class_file::ClassFile, hidden_class: bool) {
    for (i, m) in self.methods.iter_mut().enumerate() {
      m.holder = holder;
      m.idnum = i as u16;
      m.hidden |= hidden_class;
    }
  }

  /// Raw pointer to the i-th method (a stable Method* equivalent — each
  /// MethodInfo is individually Box-pinned).
  pub fn method_ptr(&self, index: usize) -> *const MethodInfo {
    &*self.methods[index] as *const MethodInfo
  }

  /// Find a method by name. Used by JFR class transformer to locate `<clinit>`.
  pub fn find_mut_by_name(&mut self, name: &str) -> Option<&mut MethodInfo> {
    self.methods.iter_mut().find(|m| m.get_name() == name).map(|b| &mut **b)
  }
}

impl MethodInfo {
  /// Create a synthetic static method with the given bytecode.
  pub fn synthetic(name: &str, descriptor: &str, code: Code) -> Self {
    const FLAGS: ju2 = 0x0008 | 0x1000; // ACC_STATIC | ACC_SYNTHETIC
    Self::generated(name, descriptor, FLAGS, Attributes::new(vec![AttributeInfo::synthetic_code(code)]))
  }

  /// Method::make_method_handle_intrinsic: a method of MethodHandle for one basic
  /// signature. No class has it in its methods.
  pub(crate) fn method_handle_intrinsic(name: &str, basic_signature: &str, is_static: bool, holder: *const crate::class_loader::class_file::ClassFile) -> Self {
    const FLAGS: ju2 = 0x0100 | 0x1000 | 0x0010; // ACC_NATIVE | ACC_SYNTHETIC | ACC_FINAL
    let flags = if is_static { FLAGS | 0x0008 } else { FLAGS };
    MethodInfo { has_polymorphic_signature: true, holder, ..Self::generated(name, basic_signature, flags, Attributes::empty()) }
  }

  /// Is it such a method for MethodHandle.invokeBasic?
  pub(crate) fn is_invoke_basic(&self) -> bool { self.has_polymorphic_signature && self.is_native() && self.get_name() == "invokeBasic" }

  /// Method::is_method_handle_intrinsic: invokeBasic and the linkTo* methods with a MemberName.
  #[cfg(jit)]
  pub(crate) fn is_method_handle_intrinsic(&self) -> bool {
    self.has_polymorphic_signature && self.is_native()
      && matches!(self.get_name(), "invokeBasic" | "linkToVirtual" | "linkToStatic" | "linkToSpecial" | "linkToInterface")
  }

  /// And for MethodHandle.linkToNative?
  #[cfg(jit)]
  pub(crate) fn is_link_to_native(&self) -> bool { self.has_polymorphic_signature && self.is_native() && self.get_name() == "linkToNative" }

  fn generated(name: &str, descriptor: &str, access_flags: ju2, attributes: Attributes) -> Self {
    let receiver = if access_flags & 0x0008 == 0 { 1 } else { 0 };
    MethodInfo {
      name: intern(name),
      descriptor: intern(descriptor),
      access_flags,
      name_index: 0,
      descriptor_index: 0,
      attributes,
      has_code: true,
      code_index: 0,
      has_polymorphic_signature: false,
      holder: std::ptr::null(),
      size_of_parameters: (crate::utils::total_param_slots(descriptor) + receiver) as u16,
      result_type: Self::result_type_of(descriptor),
      idnum: 0,
      hidden: false,
      native_link: crate::native::native_args::NativeLink::new(),
      linked_code: Default::default(),
      #[cfg(jit)]
      compilation: Default::default(),
    }
  }
}
