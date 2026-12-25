use crate::class_loader::loader::BASIC_TYPE_MIRROR_MODIFIERS;
use crate::class_loader::{class_file::ClassFile, methods::MethodInfo};
use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_jdk_internal_reflect_reflection(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("getCallerClass", "()Ljava/lang/Class;") => Self::nat_reflection_get_caller_class,
      ("getClassAccessFlags", "(Ljava/lang/Class;)I") => Self::nat_reflection_get_class_access_flags,
      ("areNestMates", "(Ljava/lang/Class;Ljava/lang/Class;)Z") => Self::nat_reflection_are_nest_mates,
      _ => Self::nat_reflection,
    }
  }

  /// `("getCallerClass", "()Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reflection_get_caller_class(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_reflection_get_caller_class()
  }

  /// `("getClassAccessFlags", "(Ljava/lang/Class;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reflection_get_class_access_flags(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_class_access_flags(args)
  }

  /// `("areNestMates", "(Ljava/lang/Class;Ljava/lang/Class;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reflection_are_nest_mates(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_are_nest_mates(args)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reflection(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "jdk/internal/reflect/Reflection".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  fn exec_native_reflection_get_caller_class(&mut self) -> Result<types::Slot> {
    // JVM_GetCallerClass. This native method has no frame, and the first one is that of
    // the @CallerSensitive method that asks.
    let mut n = 1;
    let caller = loop {
      let Some(frame) = self.java_vframes().nth(n) else { return Ok(types::Slot::NULL) };
      n += 1;
      // Without a method: a lambda form's.
      let Some(method) = frame.method() else { continue };
      let method: *const MethodInfo = method;
      // SAFETY: methods and their classes stay as long as the VM.
      if !self.is_ignored_by_security_stack_walk(unsafe { &*method })? { break unsafe { (*(*method).holder()).get_name() }; }
    };
    let class = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), caller)?.get_ref();
    Ok(types::Slot::obj_ref(class))
  }

  /// Method::is_ignored_by_security_stack_walk
  fn is_ignored_by_security_stack_walk(&mut self, method: &MethodInfo) -> Result<bool> {
    if method.is_compiled_lambda_form() { return Ok(true); }
    // SAFETY: the holder outlives its method.
    let holder = unsafe { &*method.holder() };
    if holder.get_name() == "java/lang/reflect/Method" && method.get_name() == "invoke" { return Ok(true); }
    let accessor: *const ClassFile = vm!(self, class_loader).get("jdk/internal/reflect/MethodAccessorImpl")?;
    self.klass_is_subtype_of(holder, accessor)
  }

  fn exec_native_get_class_access_flags(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // JVM_GetClassAccessFlags
    let mirror = args.params[0].as_ref();
    let flags = if self.class_obj_is_primitive(mirror)? {
      BASIC_TYPE_MIRROR_MODIFIERS
    } else {
      // An array class has none.
      self.instance_class_of(mirror)?.map_or(0, |class| class.get_access_flags() as i32)
    };
    Ok(types::Slot::int(flags))
  }

  fn exec_native_are_nest_mates(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    Ok(types::Slot::int(self.are_nest_mates([args.params[0].as_ref(), args.params[1].as_ref()])? as i32))
  }
}
