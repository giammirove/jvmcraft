use crate::class_loader::dictionary::symbolic_name;
use color_eyre::eyre::{eyre, Result};
use core::panic;

use crate::{
  notimpl,
  runtime::{
    errors,
    jvm::*,
    types,
  },
  utils::class_to_dotclass,
};

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_class(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("getPrimitiveClass", "(Ljava/lang/String;)Ljava/lang/Class;") => Self::nat_class_get_primitive_class,
      ("initClassName", "()Ljava/lang/String;") => Self::nat_class_init_class_name,
      ("isPrimitive", "()Z") => Self::nat_class_is_primitive,
      ("isInstance", "(Ljava/lang/Object;)Z") => Self::nat_class_is_instance,
      ("desiredAssertionStatus0", "(Ljava/lang/Class;)Z") => Self::nat_class_desired_assertion_status0,
      ("getRawAnnotations", "()[B") => Self::nat_class_get_raw_annotations,
      ("getRawTypeAnnotations", "()[B") => Self::nat_class_get_raw_type_annotations,
      ("isArray", "()Z") => Self::nat_class_is_array,
      (
        "forName0",
        "(Ljava/lang/String;ZLjava/lang/ClassLoader;Ljava/lang/Class;)Ljava/lang/Class;",
      ) => Self::nat_class_for_name0,
      ("getDeclaredMethods0", "(Z)[Ljava/lang/reflect/Method;") => Self::nat_class_get_declared_methods0,
      ("getConstantPool", "()Ljdk/internal/reflect/ConstantPool;") => Self::nat_class_get_constant_pool,
      ("getPermittedSubclasses0", "()[Ljava/lang/Class;") => Self::nat_class_get_permitted_subclasses0,
      ("getInterfaces0", "()[Ljava/lang/Class;") => Self::nat_class_get_interfaces0,
      ("isInterface", "()Z") => Self::nat_class_is_interface,
      ("getDeclaredConstructors0", "(Z)[Ljava/lang/reflect/Constructor;") => Self::nat_class_get_declared_constructors0,
      ("getModifiers", "()I") => Self::nat_class_get_modifiers,
      ("getGenericSignature0", "()Ljava/lang/String;") => Self::nat_class_get_generic_signature0,
      ("isAssignableFrom", "(Ljava/lang/Class;)Z") => Self::nat_class_is_assignable_from,
      ("getSuperclass", "()Ljava/lang/Class;") => Self::nat_class_get_superclass,
      ("getDeclaredFields0", "(Z)[Ljava/lang/reflect/Field;") => Self::nat_class_get_declared_fields0,
      ("isRecord0", "()Z") => Self::nat_class_is_record0,
      ("getRecordComponents0", "()[Ljava/lang/reflect/RecordComponent;") => Self::nat_class_get_record_components0,
      ("getSimpleBinaryName0", "()Ljava/lang/String;") => Self::nat_class_get_simple_binary_name0,
      ("isHidden", "()Z") => Self::nat_class_is_hidden,
      ("getEnclosingMethod0", "()[Ljava/lang/Object;") => Self::nat_class_get_enclosing_method0,
      ("getDeclaringClass0", "()Ljava/lang/Class;") => Self::nat_class_get_declaring_class0,
      ("getDeclaredClasses0", "()[Ljava/lang/Class;") => Self::nat_class_get_declared_classes0,
      ("getNestHost0", "()Ljava/lang/Class;") => Self::nat_class_get_nest_host0,
      ("getNestMembers0", "()[Ljava/lang/Class;") => Self::nat_class_get_nest_members0,
      // JVM_GetClassFileVersion: primitives report the VM's latest major
      // version (minor 0); instance classes (minor << 16) | major. Arrays never
      // reach here (Class.getClassFileVersion maps them to their element type).
      // JVM_GetClassAccessFlags: primitives -> ABSTRACT|FINAL|PUBLIC; otherwise
      // the class's own access_flags & JVM_ACC_WRITTEN_FLAGS (raw: ACC_SUPER is
      // kept and InnerClasses is NOT consulted — that is getModifiers' job).
      // Arrays never reach here (Class.getClassAccessFlagsRaw uses elementType).
      ("getClassAccessFlagsRaw0", "()I") => Self::nat_class_get_class_access_flags_raw0,
      ("getClassFileVersion0", "()I") => Self::nat_class_get_class_file_version0,
      ("getProtectionDomain0", "()Ljava/security/ProtectionDomain;") => Self::nat_class_get_protection_domain0,
      // 1:1 with HotSpot's JVM_GetClassSigners
      // (src/hotspot/share/prims/jvm.cpp:1243). Reads `signers` field on the
      // Class mirror; null for primitives, arrays, and any class that never
      // had setSigners called. We never call setSigners so the field is
      // always null — the unsigned-class case HotSpot returns nullptr for.
      ("getSigners", "()[Ljava/lang/Object;") => Self::nat_class_get_signers,
      // 1:1 with HotSpot's JVM_SetClassSigners — stores the array in the
      // mirror's `signers` field. We don't track signers, so treat as no-op
      // (matches HotSpot's behaviour for primitive and array classes).
      ("setSigners", "([Ljava/lang/Object;)V") => Self::nat_class_set_signers,
      _ => Self::nat_class,
    }
  }

  /// `("getPrimitiveClass", "(Ljava/lang/String;)Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_primitive_class(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_primitive_class(args)
  }

  /// `("initClassName", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_init_class_name(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_init_class_name(args)
  }

  /// `("isPrimitive", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_primitive(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_primitive(args)
  }

  /// `("isInstance", "(Ljava/lang/Object;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_instance(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_instance(args)
  }

  /// `("desiredAssertionStatus0", "(Ljava/lang/Class;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_desired_assertion_status0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // JVM_DesiredAssertionStatus
    let class = args.params[0].as_ref();
    let is_system_class = vm!(self, heap).get_obj_view(class)?.get_field("classLoader")?.is_null();
    let class = symbolic_name(vm!(self, heap).mirror_name(class)?);
    Ok(types::Slot::int(crate::runtime::arguments::arguments().assertions.enabled(&class, is_system_class) as i32))
  }

  /// `("getRawAnnotations", "()[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_raw_annotations(&mut self, args: &crate::native::native_args::NativeArgs, _: &str, _: &str, _: &str) -> Result<types::Slot> {
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), args.recv().as_ref()).ok();
    self.bytes_or_null(class.and_then(|c| c.get_raw_annotations()))
  }

  /// `("getRawTypeAnnotations", "()[B")` (JVM_GetClassTypeAnnotations)
  fn nat_class_get_raw_type_annotations(&mut self, args: &crate::native::native_args::NativeArgs, _: &str, _: &str, _: &str) -> Result<types::Slot> {
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), args.recv().as_ref()).ok();
    self.bytes_or_null(class.and_then(|c| c.raw_type_annotations()))
  }

  /// Annotations::make_java_array
  pub(crate) fn bytes_or_null(&self, bytes: Option<&[u8]>) -> Result<types::Slot> {
    let Some(bytes) = bytes else { return Ok(types::Slot::NULL) };
    let elements = bytes.iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
    Ok(types::Slot::obj_ref(vm!(self, heap).alloc_array("byte", elements, bytes.len())?))
  }

  /// `("isArray", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_array(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_array(args)
  }

  /// `( "forName0", "(Ljava/lang/String;ZLjava/lang/ClassLoader;Ljava/lang/Class;)Ljava/lang/Class;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_for_name0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_for_name0(args)
  }

  /// `("getDeclaredMethods0", "(Z)[Ljava/lang/reflect/Method;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_declared_methods0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_declared_methods0(args)
  }

  /// `("getConstantPool", "()Ljdk/internal/reflect/ConstantPool;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_constant_pool(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_constant_pool(args)
  }

  /// `("getPermittedSubclasses0", "()[Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_permitted_subclasses0(&mut self, args: &crate::native::native_args::NativeArgs, _: &str, _: &str, _: &str) -> Result<types::Slot> {
    // SAFETY: a mirror's class isn't unloaded while the mirror is reachable.
    let class = unsafe { &*vm!(self, heap).mirror_klass(args.recv().as_ref())? };
    let Some(permitted) = class.permitted_subclasses() else { return Ok(types::Slot::NULL) };
    let _scope = self.scratch_scope();
    let mut mirrors = vec![];
    for name in &permitted {
      match self.resolve_class_for(class, name).and_then(|found| self.check_klass_accessibility(class, &found).map(|()| found)) {
        Ok(found) => {
          let mirror = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &found)?;
          mirrors.push(self.gc_root(mirror));
        }
        Err(e) => {
          let thrown = self.report_to_exception(&e).0;
          // Those that aren't there are left out.
          if self.is_instance_of(thrown, "java/lang/VirtualMachineError")? { return Err(errors::PendingException(thrown).into()); }
        }
      }
    }
    let mirrors: Vec<_> = mirrors.iter().map(|mirror| types::Slot::obj_ref(mirror.get())).collect();
    let count = mirrors.len();
    Ok(types::Slot::obj_ref(vm!(self, heap).alloc_array("java/lang/Class", mirrors, count)?))
  }

  /// `("getInterfaces0", "()[Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_interfaces0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    // A primitive type has no class, and so none.
    // SAFETY: classes stay as long as the VM.
    let interfaces = unsafe { vm!(self, heap).mirror_klass(this_ref)?.as_ref() }
      .map(|c| c.get_interfaces().to_vec())
      .unwrap_or_default();
    let mut iface_classes: Vec<types::Slot> = vec![];
    for iface in &interfaces {
      let class_obj = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), iface)?;
      iface_classes.push(types::Slot::obj_ref(class_obj));
    }
    let len = iface_classes.len();
    let arr = vm!(self, heap).alloc_array("Ljava/lang/Class;", iface_classes, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("isInterface", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_interface(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_class_is_interface(args)
  }

  /// `("getDeclaredConstructors0", "(Z)[Ljava/lang/reflect/Constructor;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_declared_constructors0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_declared_constructors0(args)
  }

  /// `("getModifiers", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_modifiers(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_modifiers(args)
  }

  /// `("getGenericSignature0", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_generic_signature0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let class_name = vm!(self, heap).mirror_name(this_ref)?;
    // HotSpot: return null for arrays and primitives
    if class_name.starts_with("[") || crate::runtime::types::is_primitive(class_name) {
      return Ok(types::Slot::NULL);
    } else if let Some(sig) = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this_ref).ok().and_then(|c| c.get_signature()) {
      let str_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &sig)?;
      return Ok(types::Slot::obj_ref(str_ref));
    } else {
      return Ok(types::Slot::NULL);
    }
    Ok(types::Slot::NONE)
  }

  /// `("isAssignableFrom", "(Ljava/lang/Class;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_assignable_from(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_assignable_from(args)
  }

  /// `("getSuperclass", "()Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_superclass(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_superclass(args)
  }

  /// `("getDeclaredFields0", "(Z)[Ljava/lang/reflect/Field;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_declared_fields0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_declared_fields0(args)
  }

  /// `("isRecord0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_record0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let is_rec = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this_ref).map(|c| c.is_record()).unwrap_or(false);
    Ok(types::Slot::int(is_rec as i32))
  }

  /// `("getRecordComponents0", "()[Ljava/lang/reflect/RecordComponent;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_record_components0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // java_lang_reflect_RecordComponent::create
    let [this_ref] = self.init_class_with("java/lang/reflect/RecordComponent", [args.recv().as_ref()])?;
    let class_name = vm!(self, heap).mirror_name(this_ref)?.to_owned();
    let class_name = class_name.as_str();
    // SAFETY: classes stay as long as the VM.
    let class = unsafe { &*(vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this_ref)? as *const crate::class_loader::class_file::ClassFile) };
    let comp_info: Option<Vec<(String, String, Option<String>)>> = class.get_record().map(|r| {
      r.get_components().iter().map(|c| {
        let n = class.resolve_name(c.get_name_index()).unwrap_or_default();
        let d = class.resolve_name(c.get_descriptor_index()).unwrap_or_default();
        let sig = c.get_signature_index().and_then(|idx| class.resolve_name(idx).ok());
        (n, d, sig)
      }).collect()
    });
    let this_ref = if let Some(components) = &comp_info {
      let mirror = self.gc_root(this_ref);
      for (_, descriptor, _) in components { self.resolve_types_for(class, descriptor)?; }
      let is_accessor = |m: &crate::class_loader::methods::MethodInfo| components.iter().any(|(name, _, _)| m.get_name() == name && m.get_descriptor().starts_with("()"));
      self.resolve_methods_for_reflection(mirror.get(), is_accessor)?
    } else { this_ref };
    if let Some(components) = comp_info {
      let count = components.len();
      let mut elems = Vec::with_capacity(count);
      for (comp_name, comp_desc, comp_sig) in &components {
        let rc_ref = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/reflect/RecordComponent")?;
        // name: String
        let name_str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), comp_name)?;
        vm!(self, heap).get_obj_view(rc_ref)?.put_field("name", types::Slot::obj_ref(name_str))?;
        // clazz: Class<?>
        vm!(self, heap).get_obj_view(rc_ref)?.put_field("clazz", types::Slot::obj_ref(this_ref))?;
        // type: Class<?> — convert descriptor to class name and get Class object
        let type_class_name = crate::utils::descriptor_to_classname(comp_desc);
        let type_class_name = class.known_class(&type_class_name).ok_or_else(|| eyre!("{type_class_name} isn't resolved"))?;
        let type_class_ref = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), &type_class_name)?.get_ref();
        vm!(self, heap).get_obj_view(rc_ref)?.put_field("type", types::Slot::obj_ref(type_class_ref))?;
        // accessor: Method — create a Method object for the component accessor
        // accessor: HotSpot java_lang_reflect_RecordComponent::create looks
        // up `name()descriptor` in the class and builds it with
        // Reflection::new_method — the same Method object
        // getDeclaredMethods returns (generic signature, flags,
        // annotations). Null if the class declares no such method.
        let accessor_desc = format!("(){}", comp_desc);
        let accessor = vm!(self, class_loader).get(class_name)?.get_methods().iter()
          .enumerate()
          .find(|(_, m)| m.get_name() == comp_name && m.get_descriptor() == accessor_desc)
          .map(|(i, m)| (i, m.clone()));
        let method_ref = match accessor {
          Some((slot, m)) => vm!(self, heap)
            .alloc_reflect_method(vm_mut!(self, class_loader), class_name, &m, slot as i32)?,
          None => 0,
        };
        vm!(self, heap).get_obj_view(rc_ref)?.put_field("accessor", types::Slot::obj_ref(method_ref))?;
        // signature: generic signature string (e.g. "TT;") or null
        if let Some(sig) = comp_sig {
          let sig_str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), sig)?;
          vm!(self, heap).get_obj_view(rc_ref)?.put_field("signature", types::Slot::obj_ref(sig_str))?;
        }
        elems.push(types::Slot::obj_ref(rc_ref));
      }
      let arr_ref = vm!(self, heap).alloc_array("java/lang/reflect/RecordComponent", elems, count)?;
      return Ok(types::Slot::obj_ref(arr_ref));
    } else {
      return Ok(types::Slot::NULL);
    }
    Ok(types::Slot::NONE)
  }

  /// `("getSimpleBinaryName0", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_simple_binary_name0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let class_name = symbolic_name(vm!(self, heap).mirror_name(this_ref)?);
    // HotSpot: look in InnerClasses attribute for this class's entry and return inner_name.
    let simple_name = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this_ref).ok().and_then(|c| {
      c.get_inner_classes().and_then(|ic| {
        for entry in ic.get_inner_classes() {
          let entry_name = entry.get_name();
          if !entry_name.is_empty() && class_name.ends_with(entry_name) {
            let prefix_len = class_name.len() - entry_name.len();
            if prefix_len > 0 && class_name.as_bytes()[prefix_len - 1] == b'$' {
              return Some(entry_name.to_string());
            }
          }
        }
        None
      })
    });
    if let Some(name) = simple_name {
      let str_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &name)?;
      return Ok(types::Slot::obj_ref(str_ref));
    } else {
      return Ok(types::Slot::NULL);
    }
    Ok(types::Slot::NONE)
  }

  /// `("isHidden", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_is_hidden(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_hidden(args)
  }

  /// `("getEnclosingMethod0", "()[Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_enclosing_method0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_enclosing_method0(args)
  }

  /// `("getDeclaringClass0", "()Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_declaring_class0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_declaring_class0(args)
  }

  /// `("getDeclaredClasses0", "()[Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_declared_classes0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_declared_classes0(args)
  }

  /// `("getNestHost0", "()Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_nest_host0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_nest_host0(args)
  }

  /// `("getNestMembers0", "()[Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_nest_members0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_nest_members0(args)
  }

  /// `("getClassAccessFlagsRaw0", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_class_access_flags_raw0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    const JVM_ACC_WRITTEN_FLAGS: i32 = 0x7FFF;
    let this = args.recv().as_ref();
    let flags = if self.class_obj_is_primitive(this)? {
      crate::class_loader::loader::BASIC_TYPE_MIRROR_MODIFIERS
    } else {
      vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this)?.get_access_flags() as i32 & JVM_ACC_WRITTEN_FLAGS
    };
    Ok(types::Slot::int(flags))
  }

  /// `("getClassFileVersion0", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_class_file_version0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this = args.recv().as_ref();
    let version = if self.class_obj_is_primitive(this)? {
      crate::native::native_impl::jvm_classfile_major_version()? as i32
    } else {
      let cf = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), this)?;
      ((cf.get_minor_version() as i32) << 16) | cf.get_major_version() as i32
    };
    Ok(types::Slot::int(version))
  }

  /// `("getProtectionDomain0", "()Ljava/security/ProtectionDomain;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_protection_domain0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    Ok(types::Slot::NULL)
  }

  /// `("getSigners", "()[Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_get_signers(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    Ok(types::Slot::NULL)
  }

  /// `("setSigners", "([Ljava/lang/Object;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class_set_signers(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _signers = args.params[0];
    let _this = args.recv();
    Ok(types::Slot::NONE)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_class(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/lang/Class".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  pub(crate) fn exec_native_get_primitive_class(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // Class.getPrimitiveClass("int") -> so push `Class` ref  then the "int"
    let str_obj_ref = args.params[0];
    let str_ref = str_obj_ref.as_ref();

    if str_ref == 0 {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0); return Ok(types::Slot::NONE);
    }

    let class_name: &str = &vm!(self, heap).get_string(str_ref)?;

    let class_name = crate::utils::PrimitiveType::from_name(class_name)
      .map(|p| p.name())
      .unwrap_or_else(|| notimpl!(class_name));

    let class_ref = vm!(self, heap)
      .get_class_instance( vm_mut!(self, class_loader), class_name)?
      .get_ref();

    let ret_value = types::Slot::obj_ref(class_ref);
    Ok(ret_value)
  }

  // private native String initClassName();
  pub(crate) fn exec_native_init_class_name(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let obj_ref = args.recv().as_ref();

    let class_name = {
      let obj = vm!(self, heap).get_obj_view(obj_ref)?;
      let raw = obj.get_classname();

      class_to_dotclass(raw)
    };

    let string = vm!(self, heap)
      .alloc_string( vm_mut!(self, class_loader), &class_name)?;

    let obj = vm!(self, heap).get_obj_view(obj_ref)?;

    obj.new_field("name", types::Slot::obj_ref(string))?;
    Ok(types::Slot::obj_ref(string))
  }

  /// public native boolean isPrimitive();
  pub(crate) fn exec_native_is_primitive(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // JVM_IsPrimitiveClass: java_lang_Class::is_primitive(mirror) — a
    // primitive mirror is the one with no klass.
    let obj_ref = args.recv().as_ref();
    let is_primitive = vm!(self, heap).mirror_klass(obj_ref)?.is_null();
    let ret_value = types::Slot::int(is_primitive as i32);
    Ok(ret_value)
  }

  /// public native boolean isHidden();
  pub(crate) fn exec_native_is_hidden(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // JVM_IsHiddenClass. A primitive's mirror has no class.
    let klass = vm!(self, heap).mirror_klass(args.recv().as_ref())?;
    // SAFETY: classes stay as long as the VM.
    let is_hidden = unsafe { klass.as_ref() }.is_some_and(|class| class.is_hidden_class);
    Ok(types::Slot::int(is_hidden as i32))
  }

  fn exec_native_get_enclosing_method0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj = args.recv().as_ref();

    let classname = vm!(self, heap).mirror_name(class_obj)?;
    if crate::runtime::types::is_primitive(classname) || classname.starts_with("[") {
      return Ok(types::Slot::NULL);
    }

    let class = vm!(self, heap)
      .get_class_from_class_obj( vm_mut!(self, class_loader), class_obj)?;

    let ret_value = if let Some(enclosing_info) = class.get_enclosing_method() {
      let cp = enclosing_info.clone();

      // The EnclosingMethod attribute exists iff the class is local or
      // anonymous (JVMS 4.7.7). Return a 3-element Object[] {enclosingClass,
      // methodName, methodDescriptor} — HotSpot's get_enclosing_method_info.
      // When the class is enclosed by a field/instance initializer rather than
      // a method, the method_index is 0: keep the array but leave name/desc
      // null (Class.getEnclosingMethod handles the null method). Returning NULL
      // here would make isLocalOrAnonymousClass() false and break
      // isAnonymousClass()/getSimpleName() for anonymous classes.
      // SAFETY: classes stay as long as the VM.
      let holder = unsafe { &*(class as *const crate::class_loader::class_file::ClassFile) };
      let enclosing = self.resolve_class_for(holder, cp.get_classname())?;
      let declaring_class_obj = vm!(self, heap)
        .alloc_class_obj( vm_mut!(self, class_loader), &enclosing)?;
      let (name_slot, desc_slot) = if cp.define_in_method() {
        let name_str = vm!(self, heap)
          .alloc_string( vm_mut!(self, class_loader), cp.get_method_name())?;
        let desc_str = vm!(self, heap)
          .alloc_string( vm_mut!(self, class_loader), cp.get_method_descriptor())?;
        (types::Slot::obj_ref(name_str), types::Slot::obj_ref(desc_str))
      } else {
        (types::Slot::NULL, types::Slot::NULL)
      };

      let arr = vm!(self, heap).alloc_array(
        "java/lang/Object",
        vec![types::Slot::obj_ref(declaring_class_obj), name_slot, desc_slot],
        3,
      )?;
      types::Slot::obj_ref(arr)
    } else {
      types::Slot::NULL
    };

    Ok(ret_value)
  }

  fn exec_native_get_declaring_class0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj = args.recv().as_ref();

    let classname = vm!(self, heap).mirror_name(class_obj)?;
    if crate::runtime::types::is_primitive(classname) || classname.starts_with("[") {
      return Ok(types::Slot::NULL);
    }

    let class = vm!(self, heap)
      .get_class_from_class_obj( vm_mut!(self, class_loader), class_obj)?;

    // HotSpot: find InnerClasses entry where inner_class == this class, return outer_class.
    let ret_value = if let Some(inner_classes) = class.get_inner_classes() {
      let mut found = types::Slot::NULL;
      for entry in inner_classes.get_inner_classes() {
        if entry.get_inner_class_name() == symbolic_name(classname) && !entry.get_outer_class_name().is_empty() {
          // SAFETY: classes stay as long as the VM.
          let holder = unsafe { &*(class as *const crate::class_loader::class_file::ClassFile) };
          let outer_name = self.resolve_class_for(holder, entry.get_outer_class_name())?;
          let outer_class = vm!(self, heap)
            .get_class_instance( vm_mut!(self, class_loader), &outer_name)?
            .get_ref();
          found = types::Slot::obj_ref(outer_class);
          break;
        }
      }
      found
    } else {
      types::Slot::NULL
    };

    Ok(ret_value)
  }

  // HotSpot JVM_GetDeclaredClasses: the member classes/interfaces declared in
  // this class — InnerClasses entries whose OUTER class is this class (and which
  // have a non-empty inner name; anonymous/local classes have inner_name==0 and
  // are excluded). Returns an empty array (never null) for classes with none.
  fn exec_native_get_declared_classes0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj = args.recv().as_ref();
    let classname = vm!(self, heap).mirror_name(class_obj)?;

    let mut members: Vec<types::Slot> = vec![];
    if !crate::runtime::types::is_primitive(classname)
      && !classname.starts_with('[')
    {
      let class = vm!(self, heap)
        .get_class_from_class_obj(vm_mut!(self, class_loader), class_obj)?;
      if let Some(inner_classes) = class.get_inner_classes() {
        // Collect names first to avoid holding the ClassFile borrow across allocs.
        let mut names: Vec<String> = vec![];
        for entry in inner_classes.get_inner_classes() {
          if entry.get_outer_class_name() == symbolic_name(classname)
            && !entry.get_name().is_empty()
            && !entry.get_inner_class_info_name().is_empty()
          {
            names.push(entry.get_inner_class_info_name().to_owned());
          }
        }
        // SAFETY: classes stay as long as the VM.
        let holder = unsafe { &*(class as *const crate::class_loader::class_file::ClassFile) };
        for name in &mut names { *name = self.resolve_class_for(holder, name)?; }
        for name in names {
          let class_ref = vm!(self, heap)
            .get_class_instance(vm_mut!(self, class_loader), &name)?
            .get_ref();
          members.push(types::Slot::obj_ref(class_ref));
        }
      }
    }

    let len = members.len();
    let arr = vm!(self, heap).alloc_array("Ljava/lang/Class;", members, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  pub(crate) fn exec_native_is_instance(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let obj_ref = args.params[0].as_ref(); // other object
    let this_ref = args.recv().as_ref(); // this Class<T>

    if obj_ref == 0 {
      // isInstance(null) is always false
      return Ok(types::Slot::int(false as i32));
    }

    // JVM_IsInstance: obj->is_a(mirror's klass). A primitive mirror (no
    // klass) has no instances.
    let this_k = vm!(self, heap).mirror_klass(this_ref)?;
    let obj_k = vm!(self, heap).obj_klass(obj_ref);
    let is_instance = if this_k.is_null() || obj_k.is_null() {
      false
    } else {
      self.klass_is_subtype_of(obj_k, this_k)?
    };
    let ret_value = types::Slot::int(is_instance as i32);
    Ok(ret_value)
  }

  /// 1:1 HotSpot InstanceKlass::nest_host (instanceKlass.cpp). A class
  /// defined with a dynamic nest host (hidden nestmate) uses it. Otherwise, with
  /// a NestHost attribute, the named host is used only if it resolves, is an
  /// instance class in the same runtime package, and lists this class in its
  /// NestMembers (InstanceKlass::has_nest_member, a by-name check that loads
  /// nothing). Any failure, or no attribute at all, makes the class its own nest
  /// host. HotSpot records and clears non-VME resolution errors here
  /// (SystemDictionary::add_nest_host_error), so a failed host lookup falls back
  /// to self rather than propagating.
  pub(crate) fn nest_host_of(&mut self, class_name: &str) -> Result<String> {
    let (dynamic_host, attr_host) = {
      let class = vm_mut!(self, class_loader).get(class_name)?;
      let attr_host = match class.get_nest_host() {
        Some(nh) => Some(class.resolve_class_name(nh.get_host_class_index())?),
        None => None,
      };
      (class.dynamic_nest_host.clone(), attr_host)
    };
    if let Some(host) = dynamic_host {
      return Ok(host);
    }
    let Some(host_name) = attr_host else {
      return Ok(class_name.to_string());
    };
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*(vm!(self, class_loader).get(class_name)? as *const crate::class_loader::class_file::ClassFile) };
    let Ok(host_name) = self.resolve_class_for(holder, &host_name) else { return Ok(class_name.to_string()) };
    fn package_of(name: &str) -> String {
      let name = symbolic_name(name);
      name.rfind('/').map(|i| name[..i].to_owned()).unwrap_or_default()
    }
    // klass_at resolves the host first; a CP class entry naming an array is
    // never an instance klass ("host is not an instance class").
    if host_name.starts_with('[') {
      return Ok(class_name.to_string());
    }
    let host = match vm_mut!(self, class_loader).get(&host_name) {
      Ok(h) => h,
      Err(_) => return Ok(class_name.to_string()),
    };
    if package_of(&host_name) != package_of(class_name) {
      return Ok(class_name.to_string());
    }
    let is_member = host.get_nest_members().is_some_and(|nm| {
      nm.get_classes().iter().any(|&idx| {
        host.resolve_class_name(idx).is_ok_and(|n| symbolic_name(&n) == symbolic_name(class_name))
      })
    });
    Ok(if is_member { host_name } else { class_name.to_string() })
  }

  /// 1:1 HotSpot JVM_GetNestHost: the mirror of ck->nest_host(). Class.getNestHost
  /// already handled primitives and arrays before calling this.
  fn exec_native_get_nest_host0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj = args.recv().as_ref();
    let class_name = vm!(self, heap).mirror_name(class_obj)?;
    let host = self.nest_host_of(class_name)?;
    let host_ref = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &host)?;
    let ret_value = types::Slot::obj_ref(host_ref);
    Ok(ret_value)
  }

  /// 1:1 HotSpot JVM_GetNestMembers (jvm.cpp): [host, members...]. The host
  /// always comes first. Each NestMembers entry of the host is resolved; entries
  /// that fail to resolve (non-VME, cleared), that are not instance classes, or
  /// whose own nest host is not this host are skipped and the array compacted.
  /// Class.getNestMembers already handled primitives and arrays.
  fn exec_native_get_nest_members0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj = args.recv().as_ref();
    let class_name = vm!(self, heap).mirror_name(class_obj)?;
    let host = self.nest_host_of(class_name)?;
    let member_names: Vec<String> = {
      let host_class = vm_mut!(self, class_loader).get(&host)?;
      match host_class.get_nest_members() {
        Some(nm) => nm.get_classes().iter()
          .map(|&idx| host_class.resolve_class_name(idx))
          .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
      }
    };
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*(vm!(self, class_loader).get(&host)? as *const crate::class_loader::class_file::ClassFile) };
    let mut resolved = vec![];
    // A failure is cleared, and the entry skipped.
    for member in member_names.iter().filter(|m| !m.starts_with('[')) { resolved.extend(self.resolve_class_for(holder, member)); }
    let host_ref = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &host)?;
    let mut mirrors: Vec<types::Slot> = vec![types::Slot::obj_ref(host_ref)];
    for member in &resolved {
      if vm_mut!(self, class_loader).get(member).is_err() {
        continue; // resolution failure: HotSpot clears it and skips the entry
      }
      if self.nest_host_of(member)? != host {
        continue; // member claims a different nest host
      }
      let member_ref = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), member)?;
      mirrors.push(types::Slot::obj_ref(member_ref));
    }
    let len = mirrors.len();
    let arr = vm!(self, heap).alloc_array("Ljava/lang/Class;", mirrors, len)?;
    let ret_value = types::Slot::obj_ref(arr);
    Ok(ret_value)
  }
}
