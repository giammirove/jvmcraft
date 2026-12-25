use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_ref_reference(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("refersTo0", "(Ljava/lang/Object;)Z") => Self::nat_reference_refers_to0,
      ("clear0", "()V") => Self::nat_reference_clear0,
      ("waitForReferencePendingList", "()V") => Self::nat_reference_wait_for_reference_pending_list,
      ("hasReferencePendingList", "()Z") => Self::nat_reference_has_reference_pending_list,
      ("getAndClearReferencePendingList", "()Ljava/lang/ref/Reference;") => Self::nat_reference_get_and_clear_reference_pending_list,
      _ => Self::nat_reference,
    }
  }

  /// `("refersTo0", "(Ljava/lang/Object;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference_refers_to0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_lang_ref_reference_refers_to0(args)
  }

  /// `("clear0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference_clear0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_lang_ref_reference_clear0(args)
  }

  /// `("waitForReferencePendingList", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference_wait_for_reference_pending_list(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let sync = std::sync::Arc::clone(&self.sync);
    let pending = &vm!(self, heap).pending_references;
    self.blocking_native(true, || pending.wait(|| sync.is_shutdown()));
    self.unwind_if_shut_down();
    Ok(types::Slot::NONE)
  }

  /// `("hasReferencePendingList", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference_has_reference_pending_list(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(vm!(self, heap).has_pending_references() as i32))
  }

  /// `("getAndClearReferencePendingList", "()Ljava/lang/ref/Reference;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference_get_and_clear_reference_pending_list(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::obj_ref(vm!(self, heap).take_pending_references()))
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_reference(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/lang/ref/Reference".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  fn exec_native_java_lang_ref_reference_refers_to0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let target_ref = args.params[0].as_ref();

    let reference_ref = args.recv().as_ref();

    let reference = vm!(self, heap).get_obj_view(reference_ref)?;

    let referent = reference.get(&types::REFERENCE_REFERENT);

    let result = match referent {
      Ok(slot) => slot.as_ref() == target_ref,
      _ => false,
    };

    let ret_value = types::Slot::int(result as i32);
    Ok(ret_value)
  }

  fn exec_native_java_lang_ref_reference_clear0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let reference_ref = args.recv().as_ref();

    let reference = vm!(self, heap).get_obj_view(reference_ref)?;

    reference.put(&types::REFERENCE_REFERENT, types::Slot::NULL)?;
    Ok(types::Slot::NONE)
  }
}
