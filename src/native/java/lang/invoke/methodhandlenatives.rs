use color_eyre::eyre::{eyre, Result};
use log::{debug, warn};

use crate::{
  class_loader::{class_file::ClassFile, fields::FieldInfo, methods::MethodInfo},
  native::java::lang::invoke::methodhandle::{basic_type_signature, is_signature_polymorphic_intrinsic},
  runtime::{
    constants::*,
    errors,
    jvm::{link_resolver::{Call, LinkInfo}, *},
    types::{self},
  },
  utils::{classname_to_descriptor, ju4},
};

/// How a resolved method is selected (HotSpot's CallInfo).
struct CallInfo {
  ref_kind: i32,
  /// Of the vtable or, for an interface method, in the methods of the interface.
  index: i64,
  /// The class with that vtable, or the holder.
  klass: *const ClassFile,
}

impl CallInfo {
  /// Not selected by the receiver.
  fn direct(method: &MethodInfo) -> Self {
    const NONVIRTUAL_VTABLE_INDEX: i64 = -2;
    let ref_kind = if method.is_static() { REF_INVOKE_STATIC } else if method.get_name() == "<init>" { REF_NEW_INVOKE_SPECIAL } else { REF_INVOKE_SPECIAL };
    CallInfo { ref_kind, index: NONVIRTUAL_VTABLE_INDEX, klass: method.holder() }
  }
}

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_invoke_methodhandlenatives(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("init", "(Ljava/lang/invoke/MemberName;Ljava/lang/Object;)V") => Self::nat_methodhandlenatives_init,
      ("getNamedCon", "(I[Ljava/lang/Object;)I") => Self::nat_methodhandlenatives_get_named_con,
      (
        "resolve",
        "(Ljava/lang/invoke/MemberName;Ljava/lang/Class;IZ)Ljava/lang/invoke/MemberName;",
      ) => Self::nat_methodhandlenatives_resolve,
      ("getMemberVMInfo", "(Ljava/lang/invoke/MemberName;)Ljava/lang/Object;") => Self::nat_methodhandlenatives_get_member_vm_info,
      ("copyOutBootstrapArguments", "(Ljava/lang/Class;[III[Ljava/lang/Object;IZLjava/lang/Object;)V") => Self::nat_copy_out_bootstrap_arguments,
      ("objectFieldOffset", "(Ljava/lang/invoke/MemberName;)J") => Self::nat_methodhandlenatives_object_field_offset,
      ("staticFieldBase", "(Ljava/lang/invoke/MemberName;)Ljava/lang/Object;") => Self::nat_methodhandlenatives_static_field_base,
      ("staticFieldOffset", "(Ljava/lang/invoke/MemberName;)J") => Self::nat_methodhandlenatives_static_field_offset,
      ("setCallSiteTargetNormal", "(Ljava/lang/invoke/CallSite;Ljava/lang/invoke/MethodHandle;)V") |
      ("setCallSiteTargetVolatile", "(Ljava/lang/invoke/CallSite;Ljava/lang/invoke/MethodHandle;)V") => Self::nat_methodhandlenatives_set_call_site_target_normal,

      _ => Self::nat_methodhandlenatives,
    }
  }

  /// `("init", "(Ljava/lang/invoke/MemberName;Ljava/lang/Object;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_init(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_method_handle_natives_init(args)
  }

  /// `("getNamedCon", "(I[Ljava/lang/Object;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_get_named_con(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_named_con(args)
  }

  /// `( "resolve", "(Ljava/lang/invoke/MemberName;Ljava/lang/Class;IZ)Ljava/lang/invoke/MemberName;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_resolve(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_method_handle_natives_resolve(args)
  }

  /// `("getMemberVMInfo", "(Ljava/lang/invoke/MemberName;)Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_get_member_vm_info(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_member_vm_info(args)
  }

  /// `("objectFieldOffset", "(Ljava/lang/invoke/MemberName;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_object_field_offset(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_object_field_offset(args)
  }

  /// `("staticFieldBase", "(Ljava/lang/invoke/MemberName;)Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_static_field_base(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_static_field_base(args)
  }

  /// `("staticFieldOffset", "(Ljava/lang/invoke/MemberName;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_static_field_offset(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_static_field_offset(args)
  }

  /// `("setCallSiteTargetNormal", "(Ljava/lang/invoke/CallSite;Ljava/lang/invoke/MethodHandle;)V") | ("setCallSiteTargetVolatile", "(Ljava/lang/invoke/CallSite;Ljava/lang/invoke/MethodHandle;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives_set_call_site_target_normal(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let target_ref = args.params[1].as_ref();
    let callsite_ref = args.params[0].as_ref();
    #[cfg(jit)]
    self.set_call_site_target(callsite_ref, target_ref)?;
    #[cfg(not(jit))]
    vm!(self, heap).get_obj_view(callsite_ref)?.put_field("target", types::Slot::obj_ref(target_ref))?;
    // For setCallSiteTargetVolatile.
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    Ok(types::Slot::NONE)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandlenatives(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/lang/invoke/MethodHandleNatives".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  fn exec_native_method_handle_natives_init(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let ref_obj_ref = args.params[1].as_ref();
    let this_ref = args.params[0].as_ref();

    let ref_obj = vm!(self, heap).get_obj_view(ref_obj_ref)?;
    let ref_class = ref_obj.get_classname().to_string();
    let clazz_ref = ref_obj.get_field("clazz")?.as_ref();
    match ref_class.as_str() {
      "java/lang/reflect/Constructor" | "java/lang/reflect/Method" => {
        let slot = ref_obj.get_field("slot")?.as_int() as usize;
        let klass = vm!(self, heap).mirror_klass(clazz_ref)?;
        // SAFETY: classes stay as long as the VM.
        let klass = unsafe { klass.as_ref() }.ok_or_else(|| eyre!("a method of a primitive type"))?;
        let method = klass.methods_ref().method_ptr(slot);
        // Building a vtable can load classes, and so move objects.
        let this = self.gc_root(this_ref);
        let info = self.call_info(method, klass)?;
        self.init_method_member_name(this.get(), method, info)?;
      }
      "java/lang/reflect/Field" => {
        let slot = ref_obj.get_field("slot")?.as_int() as usize;
        // SAFETY: as above.
        let klass = unsafe { vm!(self, heap).mirror_klass(clazz_ref)?.as_ref() }.ok_or_else(|| eyre!("a field of a primitive type"))?;
        self.init_field_member_name(this_ref, klass, &klass.get_fields()[slot], false)?;
      }
      _ => return Err(self.alloc_exception_msg("java/lang/InternalError", "unrecognized class").into()),
    }
    Ok(types::Slot::NONE)
  }

  /// CallInfo::CallInfo: how a method that was found in `resolved` is selected.
  fn call_info(&mut self, method: *const MethodInfo, resolved: &ClassFile) -> Result<CallInfo> {
    const ACC_FINAL: u16 = 0x10;
    // SAFETY: a method and its holder stay as long as the VM.
    let m = unsafe { &*method };
    let holder = unsafe { &*m.holder() };
    // Method::can_be_statically_bound
    let is_final = !holder.is_interface() && (m.get_access_flags() | holder.get_access_flags()) & ACC_FINAL != 0;
    if m.is_static() || m.get_name() == "<init>" || m.is_private() || is_final || m.has_polymorphic_signature() { return Ok(CallInfo::direct(m)); }
    if holder.is_interface() && resolved.is_interface() {
      return Ok(CallInfo { ref_kind: REF_INVOKE_INTERFACE, index: m.idnum as i64, klass: holder });
    }
    // A default or miranda method is in the vtable of the class.
    let klass = if holder.is_interface() { resolved } else { holder };
    let index = vm!(self, class_loader).resolve_vtable_slot(klass.get_name(), m.get_name(), m.get_descriptor())?;
    Ok(CallInfo { ref_kind: REF_INVOKE_VIRTUAL, index: index as i64, klass })
  }

  /// MethodHandles::init_method_MemberName
  fn init_method_member_name(&mut self, member_name: ju4, method: *const MethodInfo, info: CallInfo) -> Result<()> {
    // SAFETY: a method stays as long as the VM.
    let m = unsafe { &*method };
    let kind = if m.get_name() == "<init>" { MN_IS_CONSTRUCTOR } else { MN_IS_METHOD };
    let flags = m.get_access_flags() as i32 | kind | info.ref_kind << MN_REFERENCE_KIND_SHIFT | if m.is_caller_sensitive() { MN_CALLER_SENSITIVE } else { 0 };
    // SAFETY: as above.
    let mirror = unsafe { &*info.klass }.java_mirror.load(std::sync::atomic::Ordering::Acquire);
    let (member_name, mirror) = if mirror != 0 { (member_name, mirror) } else {
      let member_name = self.gc_root(member_name);
      let mirror = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), unsafe { &*info.klass }.get_name())?.get_ref();
      (member_name.get(), mirror)
    };
    let member_name = vm!(self, heap).get_obj_view(member_name)?;
    member_name.put_field("clazz", types::Slot::obj_ref(mirror))?;
    member_name.put_field("flags", types::Slot::int(flags))?;
    member_name.new_field("vmindex", types::Slot::long(info.index))?;
    member_name.new_field("vmtarget", types::Slot::long(method as i64))?;
    Ok(())
  }

  /// MethodHandles::init_field_MemberName
  fn init_field_member_name(&mut self, member_name: ju4, holder: &ClassFile, field: &FieldInfo, is_setter: bool) -> Result<()> {
    let ref_kind = match (field.is_static(), is_setter) {
      (true, false) => REF_GET_STATIC,
      (true, true) => REF_PUT_STATIC,
      (false, false) => REF_GET_FIELD,
      (false, true) => REF_PUT_FIELD,
    };
    // fieldDescriptor::is_trusted_final
    let is_trusted_final = field.is_final() && (field.is_static() || holder.is_hidden_class || holder.is_record());
    let flags = field.get_access_flags() as i32 | MN_IS_FIELD | ref_kind << MN_REFERENCE_KIND_SHIFT | if is_trusted_final { MN_TRUSTED_FINAL } else { 0 };
    let member_name = self.gc_root(member_name);
    let mirror = self.mirror_of(holder)?;
    let member_name = vm!(self, heap).get_obj_view(member_name.get())?;
    member_name.put_field("clazz", types::Slot::obj_ref(mirror))?;
    member_name.put_field("flags", types::Slot::int(flags))?;
    let index = holder.get_fields().iter().position(|other| std::ptr::eq(other, field)).unwrap_or(0);
    member_name.new_field("vmindex", types::Slot::long(index as i64))?;
    Ok(())
  }

  fn exec_native_get_named_con(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("java/lang/invoke/MethodHandleNatives.getNamedCon() not implemented");
    let _args_array_ref = self.non_null_ref(args.params[1].as_ref())?;

    let _kind = args.params[0].as_int() as usize;

    let ret_value = types::Slot::int(0);
    Ok(ret_value)
  }

  /// MHN_resolve_Mem. None if there is no such member, or, for a speculative look, if there may not be.
  fn exec_native_method_handle_natives_resolve(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let _scope = self.scratch_scope();
    let member_name = self.gc_root(args.params[0].as_ref());
    let caller = args.params[1].as_ref();
    let is_speculative = args.params[3].as_int() != 0;
    // SAFETY: classes stay as long as the VM.
    let caller = if caller == 0 { None } else { unsafe { vm!(self, heap).mirror_klass(caller)?.as_ref() } };
    let flags = vm!(self, heap).get_obj_view(member_name.get())?.get_field("flags")?.as_int();
    let resolved = match self.resolve_member_name(&member_name, caller, flags) {
      // LinkResolver's exceptions: those of a speculative look aren't anybody's.
      Err(_) if is_speculative => { self.pending_exception = None; false }
      resolved => resolved?,
    };
    if resolved {
      vm!(self, heap).get_obj_view(member_name.get())?.put_field("resolution", types::Slot::NULL)?;
      return Ok(types::Slot::obj_ref(member_name.get()));
    }
    if is_speculative { return Ok(types::Slot::NULL); }
    let (class, message) = match flags & (MN_IS_METHOD | MN_IS_CONSTRUCTOR | MN_IS_FIELD) {
      MN_IS_FIELD => ("java/lang/NoSuchFieldError", "field resolution failed"),
      MN_IS_METHOD | MN_IS_CONSTRUCTOR => ("java/lang/NoSuchMethodError", "method resolution failed"),
      _ => ("java/lang/LinkageError", "resolution failed"),
    };
    Err(self.alloc_exception_msg(class, message).into())
  }

  /// MethodHandles::resolve_MemberName. Returns whether it was resolved.
  fn resolve_member_name(&mut self, member_name: &GcRoot, caller: Option<&'static ClassFile>, flags: i32) -> Result<bool> {
    let member = vm!(self, heap).get_obj_view(member_name.get())?;
    let [class, name, type_ref] = ["clazz", "name", "type"].map(|field| member.get_field(field).map(|value| value.as_ref()));
    let (class, name, type_ref) = (class?, name?, type_ref?);
    if class == 0 || name == 0 || type_ref == 0 {
      return Err(self.alloc_exception_msg("java/lang/IllegalArgumentException", "nothing to resolve").into());
    }
    // SAFETY: classes stay as long as the VM.
    let Some(mut class) = (unsafe { vm!(self, heap).mirror_klass(class)?.as_ref() }) else { return Ok(false) };
    // Those of an array are Object's.
    if class.get_name().starts_with('[') { class = self.class_named("java/lang/Object")?; }
    let name = vm!(self, heap).get_string(name)?;
    if name == "<clinit>" { return Ok(false); }
    let ref_kind = flags >> MN_REFERENCE_KIND_SHIFT & MN_REFERENCE_KIND_MASK;
    let descriptor = self.descriptor_of_member(type_ref)?;
    let link = LinkInfo { class, name: &name, descriptor: &descriptor, current: caller, tag: None };

    match flags & (MN_IS_METHOD | MN_IS_CONSTRUCTOR | MN_IS_FIELD) {
      MN_IS_METHOD if class.get_name() == "java/lang/invoke/MethodHandle" && is_signature_polymorphic_intrinsic(&name)
          && (ref_kind == REF_INVOKE_STATIC) == name.starts_with("linkTo") => {
        // lookup_polymorphic_method: the VM has these itself.
        let is_static = ref_kind == REF_INVOKE_STATIC;
        let method = vm!(self, class_loader).method_handle_intrinsic(&name, &basic_type_signature(&descriptor, is_static), is_static)?;
        // SAFETY: a method stays as long as the VM.
        let info = CallInfo::direct(unsafe { &*method });
        self.init_method_member_name(member_name.get(), method, info)?;
      }
      MN_IS_METHOD => {
        let call = match ref_kind {
          REF_INVOKE_STATIC => Call::Static,
          REF_INVOKE_INTERFACE => Call::Interface,
          REF_INVOKE_SPECIAL => Call::Special,
          REF_INVOKE_VIRTUAL => Call::Virtual,
          _ => return Err(self.alloc_exception_msg("java/lang/InternalError", "unrecognized MemberName format").into()),
        };
        let method = self.resolve_method(link, call)?;
        let info = match call {
          Call::Special => { let selected = self.select_special_method(link, method)?; return self.init_method_member_name(member_name.get(), selected, CallInfo::direct(selected)).map(|()| true); }
          _ => self.call_info(method, class)?,
        };
        self.init_method_member_name(member_name.get(), method, info)?;
      }
      MN_IS_CONSTRUCTOR => {
        if name != "<init>" { return Ok(false); }
        let method = self.resolve_method(link, Call::Special)?;
        self.init_method_member_name(member_name.get(), method, CallInfo::direct(method))?;
      }
      MN_IS_FIELD => {
        let (holder, field) = self.resolve_field(link, None)?;
        self.init_field_member_name(member_name.get(), holder, field, matches!(ref_kind, REF_PUT_FIELD | REF_PUT_STATIC))?;
      }
      _ => return Err(self.alloc_exception_msg("java/lang/InternalError", "unrecognized MemberName format").into()),
    }
    Ok(true)
  }

  /// MethodHandles::lookup_signature: of a String, a MethodType or the Class of a field.
  fn descriptor_of_member(&mut self, type_ref: ju4) -> Result<String> {
    let heap = vm!(self, heap);
    match heap.get_obj_view(type_ref)?.get_classname() {
      "java/lang/String" => heap.get_string(type_ref),
      "java/lang/invoke/MethodType" => { let descriptor = self.resolve_method_type_descriptor(type_ref)?.as_ref(); vm!(self, heap).get_string(descriptor) }
      "java/lang/Class" => Ok(classname_to_descriptor(heap.mirror_name(type_ref)?)),
      _ => Err(self.alloc_exception_msg("java/lang/InternalError", "unrecognized type").into()),
    }
  }

  /// MHN_getMemberVMInfo: the index and the target, which is the class of a field, and for a method
  /// the MemberName itself.
  fn exec_native_get_member_vm_info(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let member_name = args.params[0].as_ref();
    if member_name == 0 { return Ok(types::Slot::NULL); }
    let member_name = self.gc_root(member_name);
    let index = self.new_instance("java/lang/Long")?;
    let member = vm!(self, heap).get_obj_view(member_name.get())?;
    vm!(self, heap).get_obj_view(index)?.put_field("value", member.get_field("vmindex")?)?;
    let target = if member.get_field("flags")?.as_int() & MN_IS_FIELD != 0 { member.get_field("clazz")? } else { types::Slot::obj_ref(member_name.get()) };
    let info = vm!(self, heap).alloc_array("java/lang/Object", vec![types::Slot::obj_ref(index), target], 2)?;
    Ok(types::Slot::obj_ref(info))
  }

  // public native long objectFieldOffset(MemberName name);
  pub(crate) fn exec_native_object_field_offset(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let field_member_ref = args.params[0].as_ref(); // java/lang/invoke/MemberName;

    let field_member_obj = vm!(self, heap).get_obj_view(field_member_ref)?;

    let field_member_class_ref = field_member_obj.get_field("clazz")?.as_ref();
    let field_member_class_name = vm!(self, heap)
      .mirror_name(field_member_class_ref)?;

    let field_member_name_ref = field_member_obj.get_field("name")?.as_ref();
    let field_member_name_str = vm!(self, heap).get_string(field_member_name_ref)?;

    let offset = vm!(self, class_loader)
      .get_field_offset(field_member_class_name, &field_member_name_str)?;

    debug!(
      "{:?} {:?} {:?}",
      field_member_class_name, field_member_name_str, offset
    );

    let ret_value = types::Slot::long(offset);
    Ok(ret_value)
  }

  pub(crate) fn exec_native_static_field_base(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let field_member_ref = args.params[0].as_ref(); // java/lang/invoke/MemberName;

    let field_member_obj = vm!(self, heap).get_obj_view(field_member_ref)?;

    let field_member_class_ref = field_member_obj.get_field("clazz")?.as_ref();
    let field_member_class_name = vm!(self, heap)
      .mirror_name(field_member_class_ref)?;

    let field_member_name_ref = field_member_obj.get_field("name")?.as_ref();
    let field_member_name_str = vm!(self, heap).get_string(field_member_name_ref)?;

    let field_member_name_type_ref = field_member_obj.get_field("type")?.as_ref();
    let field_member_name_type = classname_to_descriptor(
      vm!(self, heap)
        .mirror_name(field_member_name_type_ref)?,
    );

    let (field_base_class_name, _, _) = vm!(self, class_loader).get_field_by_name_with_index(
      field_member_class_name,
      &field_member_name_str,
      &field_member_name_type,
      0,
    )?;

    let field_base_class = vm!(self, heap)
      .get_class_mirror_ref(&field_base_class_name)?;

    let ret_value = types::Slot::obj_ref(field_base_class);
    Ok(ret_value)
  }

  pub(crate) fn exec_native_static_field_offset(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let field_member_ref = args.params[0].as_ref(); // java/lang/invoke/MemberName;

    let field_member_obj = vm!(self, heap).get_obj_view(field_member_ref)?;

    let field_member_class_ref = field_member_obj.get_field("clazz")?.as_ref();
    let field_member_class_name = vm!(self, heap)
      .mirror_name(field_member_class_ref)?;

    let field_member_name_ref = field_member_obj.get_field("name")?.as_ref();
    let field_member_name_str = vm!(self, heap).get_string(field_member_name_ref)?;

    let offset = match vm!(self, class_loader).get_static_field_offset(field_member_class_name, &field_member_name_str) {
      Ok(o) => o,
      Err(_) => {
        vm!(self, class_loader).add_synthetic_static_field(field_member_class_name, &field_member_name_str)?;
        vm!(self, class_loader).get_static_field_offset(field_member_class_name, &field_member_name_str)?
      }
    };

    debug!(
      "{:?} {:?} {:?}",
      field_member_class_name, field_member_name_str, offset
    );

    let ret_value = types::Slot::long(offset);
    Ok(ret_value)
  }
}
