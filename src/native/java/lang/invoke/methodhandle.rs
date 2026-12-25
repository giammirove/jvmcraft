use crate::{
  class_loader::{class_file::{mh_link_id, ItableRef, MethodHandleResolved, MH_LINK_INTERFACE, MH_LINK_SPECIAL, MH_LINK_VIRTUAL}, methods::MethodInfo},
  runtime::{
    errors,
    jvm::*,
    types::{self},
  },
  utils::{
    descriptor_to_classname,
    get_parameters_type_descriptor, ju4,
    parse_parameter_types,
  },
};
use color_eyre::eyre::{eyre, Result};
use log::debug;

/// MethodHandles::is_signature_polymorphic_intrinsic: MethodHandle.invokeBasic and the
/// linkTo* methods, which are static.
pub(crate) fn is_signature_polymorphic_intrinsic(name: &str) -> bool {
  matches!(name, "invokeBasic" | "linkToVirtual" | "linkToStatic" | "linkToSpecial" | "linkToInterface" | "linkToNative")
}

/// MethodHandles::lookup_basic_type_signature: references are Objects and what is
/// smaller than an int is one; the last argument stays the same if `keep_last_arg`.
pub(crate) fn basic_type_signature(signature: &str, keep_last_arg: bool) -> String {
  let basic = |t: &str| match t.as_bytes()[0] {
    b'L' | b'[' => "Ljava/lang/Object;".to_owned(),
    b'Z' | b'B' | b'C' | b'S' => "I".to_owned(),
    _ => t.to_owned(),
  };
  let parameters = parse_parameter_types(get_parameters_type_descriptor(signature));
  let kept = if keep_last_arg { parameters.len().wrapping_sub(1) } else { usize::MAX };
  let parameters: String = parameters.iter().enumerate().map(|(i, t)| if i == kept { (*t).to_owned() } else { basic(t) }).collect();
  format!("({parameters}){}", basic(&signature[signature.find(')').map_or(0, |i| i + 1)..]))
}

use crate::runtime::types::WellKnownField;

pub(crate) static MH_FORM: WellKnownField = WellKnownField::new("java/lang/invoke/MethodHandle", "form");
pub(crate) static LF_VMENTRY: WellKnownField = WellKnownField::new("java/lang/invoke/LambdaForm", "vmentry");
pub(crate) static MN_VMTARGET: WellKnownField = WellKnownField::new("java/lang/invoke/MemberName", "vmtarget");
static MN_FLAGS: WellKnownField = WellKnownField::new("java/lang/invoke/MemberName", "flags");
pub(crate) static MN_VMINDEX: WellKnownField = WellKnownField::new("java/lang/invoke/MemberName", "vmindex");

impl JavaThread {
  pub(crate) fn resolve_method_type_descriptor(
    &mut self,
    method_type_ref: ju4,
  ) -> Result<types::Slot> {
    self.call_and_resolve_method_unbox(
      "java/lang/invoke/MethodType",
      "descriptorString",
      "()Ljava/lang/String;",
      &[types::Slot::obj_ref(method_type_ref)],
    )
  }

  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_invoke_methodhandle(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::IntrinsicFn {
    match (name, type_str) {
      // Native entries (call_native expects the callee to have completed):
      // enter in place exactly as a linked call site does, then run it.
      ("invokeBasic", _) => Self::nat_methodhandle_invoke_basic,
      (
        "linkToSpecial" | "linkToVirtual" | "linkToStatic" | "linkToInterface",
        _,
      ) => Self::nat_methodhandle_link_to_special,
      ("linkToNative", _) => Self::nat_methodhandle_link_to_native,

      _ => Self::nat_methodhandle,
    }
  }

  /// `("invokeBasic", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandle_invoke_basic(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    self.invoke_basic_intrinsic(JavaThread::parse_argument_stack_slots(type_str))?;
    if !self.has_pending() { self.run_frame()?; }
    Ok(None)
  }

  /// MH_invoke_UOE and MH_invokeExact_UOE: what runs if they are called other than from a linked call site.
  pub(crate) fn nat_methodhandle_invoke(&mut self, _: &crate::native::native_args::NativeArgs, _: &str, name: &str, _: &str) -> Result<types::Slot> {
    Err(self.alloc_exception_msg("java/lang/UnsupportedOperationException", &format!("MethodHandle.{name} cannot be invoked reflectively")).into())
  }

  /// `( "linkToSpecial" | "linkToVirtual" | "linkToStatic" | "linkToInterface", _, )`
  fn nat_methodhandle_link_to_special(&mut self, class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    let depth = self.frames.len();
    self.link_to_intrinsic(mh_link_id(class_name, name), JavaThread::parse_argument_stack_slots(type_str))?;
    if self.frames.len() > depth && !self.has_pending() { self.run_frame()?; }
    Ok(None)
  }

  /// `("linkToNative", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandle_link_to_native(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    self.exec_native_link_to_native(type_str)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandle(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/lang/invoke/MethodHandle".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  /// The CONSTANT_MethodHandle of a class (SystemDictionary::link_method_handle_constant).
  pub(crate) fn create_method_handle(&mut self, caller: &str, constant: MethodHandleResolved) -> Result<types::Slot> {
    let (ref_kind, descriptor) = (constant.get_ref_kind(), constant.get_method_type());
    // Making the type runs Java code, which can move other objects.
    let ty = if descriptor.starts_with('(') {
      self.create_method_type(caller, descriptor)?.as_ref()
    } else {
      self.type_mirror(caller, descriptor)?
    };
    let ty = self.gc_root(ty);
    let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), constant.get_method_name())?;
    let name = self.gc_root(name);
    let callee = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), constant.get_classname())?.get_ref();
    let callee = self.gc_root(callee);
    let caller = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), caller)?.get_ref();
    self.call_and_resolve_method_unbox(
      "java/lang/invoke/MethodHandleNatives",
      "linkMethodHandleConstant",
      "(Ljava/lang/Class;ILjava/lang/Class;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/invoke/MethodHandle;",
      &[
        types::Slot::obj_ref(caller),
        types::Slot::int(ref_kind as i32),
        types::Slot::obj_ref(callee.get()),
        types::Slot::obj_ref(name.get()),
        types::Slot::obj_ref(ty.get()),
      ],
    )
  }

  /// The mirror of the type with this descriptor in the class `caller`.
  pub(crate) fn type_mirror(&mut self, caller: &str, descriptor: &str) -> Result<crate::utils::ju4> {
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*(vm!(self, class_loader).get(caller)? as *const crate::class_loader::class_file::ClassFile) };
    self.resolve_types_for(holder, descriptor)?;
    let name = descriptor_to_classname(descriptor);
    let name = holder.known_class(&name).ok_or_else(|| eyre!("{name} isn't resolved"))?;
    Ok(vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), &name)?.get_ref())
  }

  /// SystemDictionary::find_method_handle_type, for the class `caller`.
  pub(crate) fn create_method_type(&mut self, caller: &str, method_type: &str) -> Result<types::Slot> {
    debug!("Creating method type");

    let return_type = &method_type[method_type.find(')').map_or(0, |end| end + 1)..];
    let parameter_type_str = get_parameters_type_descriptor(method_type);
    let parameter_types_str = parse_parameter_types(parameter_type_str);

    // That can run Java code, so all of them come before the first mirror.
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*(vm!(self, class_loader).get(caller)? as *const crate::class_loader::class_file::ClassFile) };
    self.resolve_types_for(holder, method_type)?;
    let return_type_class_ref = self.type_mirror(caller, return_type)?;

    let mut parameter_type_class_refs: Vec<types::Slot> = vec![];
    for pt in parameter_types_str {
      parameter_type_class_refs.push(types::Slot::obj_ref(self.type_mirror(caller, pt)?));
    }

    let method_parameters_array_ref =
      vm!(self, heap)
        .alloc_array("java/lang/Class", parameter_type_class_refs, 0)?;

    let method_type_ref = self.call_and_resolve_method_unbox(
      "java/lang/invoke/MethodType",
      "makeImpl",
      "(Ljava/lang/Class;[Ljava/lang/Class;Z)Ljava/lang/invoke/MethodType;",
      &[
        types::Slot::obj_ref(return_type_class_ref),
        types::Slot::obj_ref(method_parameters_array_ref),
        types::Slot::int(1),
      ],
    )?;

    Ok(method_type_ref)
  }

  /// The method that a MemberName has been resolved to: its vmtarget.
  fn member_target(&mut self, member_name: ju4) -> Result<&'static MethodInfo> {
    if member_name == 0 { return Err(self.alloc_exception("java/lang/NullPointerException").into()); }
    let target = self.wks_read(&MN_VMTARGET, member_name).map_or(0, |target| target.as_long()) as usize as *const MethodInfo;
    // SAFETY: a method and its class stay as long as the VM.
    unsafe { target.as_ref() }.ok_or_else(|| eyre!("linkTo: a MemberName that isn't resolved"))
  }

  /// MethodHandles::verify_klass and verify_ref_kind, which stop the VM
  fn verify_member_name(&mut self, kind: u8, member_name: ju4) {
    use crate::runtime::constants::{REF_INVOKE_INTERFACE, REF_INVOKE_SPECIAL, REF_INVOKE_STATIC, REF_INVOKE_VIRTUAL};
    assert_eq!(vm!(self, heap).classname_of(member_name), "java/lang/invoke/MemberName", "MemberName required for invokeVirtual etc.");
    let expected = match kind {
      MH_LINK_VIRTUAL => REF_INVOKE_VIRTUAL,
      MH_LINK_INTERFACE => REF_INVOKE_INTERFACE,
      MH_LINK_SPECIAL => REF_INVOKE_SPECIAL,
      _ => REF_INVOKE_STATIC,
    };
    let flags = self.wks_read(&MN_FLAGS, member_name).map_or(0, |flags| flags.as_int());
    assert_eq!(flags >> 24 & 0xf, expected, "verify_ref_kind");
  }

  /// What a linkTo* method calls (method_handle_entry_linkToVirtual and so on in methodHandles_zero.cpp), given
  /// the `target` of the MemberName: that, or what the class of the receiver selects for it, by the vmindex or
  /// by its itable. `receiver` is ignored for a static method. None: the exception is pending.
  fn select_target(&mut self, kind: u8, member_name: ju4, target: &'static MethodInfo, receiver: ju4) -> Result<Option<&'static MethodInfo>> {
    if crate::runtime::arguments::flags().VerifyMethodHandles { self.verify_member_name(kind, member_name); }
    if target.is_static() { return Ok(Some(target)); }
    if receiver == 0 { return Err(self.alloc_exception("java/lang/NullPointerException").into()); }
    if !matches!(kind, MH_LINK_VIRTUAL | MH_LINK_INTERFACE) { return Ok(Some(target)); }
    // SAFETY: classes stay as long as the VM.
    let class = unsafe { &*vm!(self, heap).obj_klass(receiver) };
    let slot = if kind == MH_LINK_VIRTUAL {
      self.wks_read(&MN_VMINDEX, member_name).and_then(|index| usize::try_from(index.as_long()).ok())
    } else {
      class.itable_slot(ItableRef { iface: target.holder(), index: target.idnum as u32 })
    };
    match slot.and_then(|slot| class.vtable.get(slot)) {
      // SAFETY: as above.
      Some(entry) if !entry.is_abstract() => Ok(Some(unsafe { &*entry.0 })),
      Some(entry) => Err(self.abstract_method_error(target, Some(entry), Some(class))),
      None if kind == MH_LINK_INTERFACE => {
        // SAFETY: as above.
        let interface = unsafe { &*target.holder() };
        if self.klass_is_subtype_of(class, interface)? { return Err(self.abstract_method_error(target, None, Some(class))); }
        self.throw_not_implemented(class.get_name(), interface.get_name());
        Ok(None)
      }
      None => Err(eyre!("linkToVirtual: {} has no method with this index", class.get_name())),
    }
  }

  /// A linkTo* method, whose last argument is a MemberName. The stack is cut to the parameters of the target,
  /// which is entered in place, or called if it is native. `arg_slots`: of all arguments.
  pub(crate) fn link_to_intrinsic(&mut self, kind: u8, arg_slots: usize) -> Result<()> {
    let top = self.frames.last().ok_or_else(|| eyre!("linkTo: no caller"))?.stack_top;
    let member_name = self.arena.buf()[top - 1].as_ref();
    let target = self.member_target(member_name)?;
    let num_args = target.size_of_parameters();
    if num_args >= arg_slots { return Err(eyre!("linkTo: {} has more parameters than there are arguments", target.get_name())); }
    let first = self.arena.buf()[top - 1 - num_args].as_ref();
    let Some(method) = self.select_target(kind, member_name, target, first)? else { return Ok(()) };
    // SAFETY: as above.
    let holder = unsafe { &*method.holder() };
    if method.is_static() && !holder.is_fully_initialized() {
      self.init_class(holder.get_name())?;
      if self.has_pending() { return Ok(()); }
    }
    // Without the MemberName and what is below the parameters (invoke_target).
    let frame = self.frames.last_mut().ok_or_else(|| eyre!("linkTo: no caller"))?;
    let (end, dropped) = (frame.stack_top - 1, arg_slots - 1 - num_args);
    frame.stack_top = end - dropped;
    if dropped > 0 { self.arena.buf_mut().copy_within(end - num_args..end, end - num_args - dropped); }
    if method.is_invoke_basic() { self.invoke_basic_intrinsic(num_args - 1) }
    else if method.is_native() { self.call_native_method(method) }
    else { self.push_basic_target_ptr_overlap(method, num_args).map(|_| ()) }
  }

  /// The method that a call of `intrinsic`, which is invokeBasic or a linkTo* method, goes to. A MemberName
  /// is taken off the arguments. None: the exception is pending.
  #[cfg(jit)]
  pub(crate) fn method_handle_target(&mut self, intrinsic: &MethodInfo, args: &mut smallvec::SmallVec<[(crate::compiler::ci::signature::BasicType, types::Slot); 16]>) -> Result<Option<&'static MethodInfo>> {
    let first = args.first().map_or(0, |(_, value)| value.as_ref());
    let target = if intrinsic.is_invoke_basic() {
      // SAFETY: a method stays as long as the VM.
      self.invoke_basic_target(first)?.map(|target| unsafe { &*target })
    } else {
      let member_name = args.pop().map_or(0, |(_, value)| value.as_ref());
      let target = self.member_target(member_name)?;
      self.select_target(mh_link_id("java/lang/invoke/MethodHandle", intrinsic.get_name()), member_name, target, first)?
    };
    let Some(target) = target else { return Ok(None) };
    // SAFETY: as above.
    let holder = unsafe { &*target.holder() };
    if target.is_static() && !holder.is_fully_initialized() {
      let _scope = self.scratch_scope();
      let roots: Vec<_> = args.iter().map(|&(ty, value)| (ty == crate::compiler::ci::signature::BasicType::Object).then(|| self.gc_root(value.as_ref()))).collect();
      self.init_class(holder.get_name())?;
      for (arg, root) in args.iter_mut().zip(roots) { if let Some(root) = root { arg.1 = types::Slot::obj_ref(root.get()); } }
      if self.has_pending() { return Ok(None); }
    }
    Ok(Some(target))
  }

  /// A well-known field of `obj` (HotSpot `obj->obj_field(offset)` with the
  /// offset computed once): the slot is resolved through the object's layout
  /// on first use, then read raw.
  #[inline]
  fn wks_read(&mut self, f: &WellKnownField, obj: ju4) -> Option<types::Slot> {
    // SAFETY: callers pass a live instance of the field's declaring class.
    unsafe { f.read_raw(obj) }.or_else(|| vm!(self, heap).get_obj_view(obj).ok().and_then(|v| f.read(&v)))
  }

  /// The method that invokeBasic of the handle `receiver` jumps to. None: that is null, and
  /// the exception is pending.
  pub(crate) fn invoke_basic_target(&mut self, receiver: ju4) -> Result<Option<*const MethodInfo>> {
    if receiver == 0 {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(None);
    }
    let form = self.wks_read(&MH_FORM, receiver).map(|s| s.as_ref()).unwrap_or(0);
    let vmentry = if form != 0 { self.wks_read(&LF_VMENTRY, form).map(|s| s.as_ref()).unwrap_or(0) } else { 0 };
    let vmtarget = if vmentry != 0 { self.wks_read(&MN_VMTARGET, vmentry).map(|s| s.as_long()).unwrap_or(0) } else { 0 };
    if vmtarget == 0 { return Err(eyre!("invokeBasic: receiver form has no resolved vmentry")); }
    Ok(Some(vmtarget as usize as *const MethodInfo))
  }

  /// Interpreter entry of the invokeBasic intrinsic, 1:1 with
  /// methodHandles_zero.cpp method_handle_entry_invokeBasic: the receiver
  /// MethodHandle sits below the `arg_count` argument slots; its
  /// form.vmentry.vmtarget is the LambdaForm method to run, entered in place
  /// (the receiver is its first parameter) and left to the running dispatch
  /// loop. A null receiver throws NullPointerException (left pending).
  pub(crate) fn invoke_basic_intrinsic(&mut self, arg_count: usize) -> Result<()> {
    let total = arg_count + 1;
    loop {
      let (top, base) = { let f = self.frames.last().unwrap(); (f.stack_top, f.stack_start) };
      if top < base + total { return Err(eyre!("invokeBasic: operand stack underflow")); }
      let recv = self.arena.buf()[top - total].as_ref();
      let Some(target) = self.invoke_basic_target(recv)? else { return Ok(()) };
      // SAFETY: vmtarget is a Box-pinned MethodInfo (set at MemberName resolution).
      let m = unsafe { &*target };
      if m.is_native() || m.get_code().is_none() || m.size_of_parameters() != total || m.holder().is_null() {
        return Err(eyre!("invokeBasic: vmentry target {} is not a LambdaForm method of {} slots", m.get_name(), total));
      }
      let holder = unsafe { &*m.holder() };
      if !holder.is_fully_initialized() {
        // Class initialization runs Java (and may GC): re-read everything after.
        let hn = holder.get_name().to_string();
        self.init_class(&hn)?;
        if self.has_pending() { return Ok(()); }
        continue;
      }
      self.push_basic_target_ptr_overlap(target, total)?;
      return Ok(());
    }
  }

  #[cfg(not(any(all(target_os = "linux", target_arch = "x86_64"), target_family = "wasm")))]
  pub(crate) fn exec_native_link_to_native(&mut self, _: &str) -> Result<Option<types::Slot>> {
    Err(eyre!("foreign downcalls are unavailable on this platform"))
  }

  #[cfg(all(jit, not(any(all(target_os = "linux", target_arch = "x86_64"), target_family = "wasm"))))]
  pub(crate) fn link_to_native(&mut self, _: &str, _: &[u64]) -> Result<types::Slot> {
    Err(eyre!("foreign downcalls are unavailable on this platform"))
  }
}
