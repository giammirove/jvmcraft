use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};

/// `VarHandle.AccessMode` method names: the signature-polymorphic access-mode
/// methods of java.lang.invoke.VarHandle (VarHandle.java `AccessMode` enum).
pub(crate) fn is_access_mode_method(name: &str) -> bool {
  matches!(
    name,
    "get" | "set" | "getVolatile" | "setVolatile" | "getAcquire" | "setRelease"
      | "getOpaque" | "setOpaque"
      | "compareAndSet" | "compareAndExchange" | "compareAndExchangeAcquire"
      | "compareAndExchangeRelease" | "weakCompareAndSetPlain" | "weakCompareAndSet"
      | "weakCompareAndSetAcquire" | "weakCompareAndSetRelease"
      | "getAndSet" | "getAndSetAcquire" | "getAndSetRelease"
      | "getAndAdd" | "getAndAddAcquire" | "getAndAddRelease"
      | "getAndBitwiseOr" | "getAndBitwiseOrRelease" | "getAndBitwiseOrAcquire"
      | "getAndBitwiseAnd" | "getAndBitwiseAndRelease" | "getAndBitwiseAndAcquire"
      | "getAndBitwiseXor" | "getAndBitwiseXorRelease" | "getAndBitwiseXorAcquire"
  )
}

impl JavaThread {
  /// `invokevirtual VarHandle.<accessMode>(...)` — HotSpot treats these as
  /// signature-polymorphic call sites (`invokehandle`): on first execution the
  /// site is linked through `MethodHandleNatives.linkMethod(callerClass,
  /// REF_invokeVirtual, VarHandle.class, name, type, appendixResult)`
  /// (LinkResolver::lookup_polymorphic_method → SystemDictionary::
  /// find_method_handle_invoker), which returns the adapter MemberName (a
  /// `VarHandleGuards.guard_*` method, or a spun LambdaForm invoker) plus an
  /// appendix (the `VarHandle.AccessDescriptor`). Every execution then calls
  /// the adapter with the original arguments followed by the appendix.
  pub(crate) fn native_dispatcher_java_lang_invoke_varhandle(
    &mut self,
    name: &str,
    type_str: &str,
  ) -> Result<Option<types::Slot>> {
    if !is_access_mode_method(name) {
      return Err(eyre!(errors::InternalError::NativeNotImplemented(
        "java/lang/invoke/VarHandle".to_string(),
        name.to_owned(),
        type_str.to_owned()
      )));
    }
    let caller: &str = self
      .frames
      .last()
      .ok_or_else(|| eyre!("VarHandle.{name}: no caller frame"))?
      .get_classname();
    let caller = unsafe { &*(caller as *const str) };
    let (adapter, appendix) = self.invokehandle_linkage(caller, "java/lang/invoke/VarHandle", name, type_str)?;
    self.varhandle_invoke_linked(adapter, appendix, type_str)
  }

  /// Link-time native lookup for `native_dispatcher_java_lang_invoke_varhandle`: one shared entry.
  pub(crate) fn lookup_java_lang_invoke_varhandle(_class_name: &str, _name: &str, _type_str: &str) -> crate::native::native_args::IntrinsicFn {
    Self::nat_java_lang_invoke_varhandle
  }

  fn nat_java_lang_invoke_varhandle(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    self.native_dispatcher_java_lang_invoke_varhandle(name, type_str)
  }

  /// The (adapter, appendix) linkage of an invokehandle call site in `caller`
  /// — a VarHandle access mode or MethodHandle.invoke/invokeExact (`defc`
  /// names which) — linking it on first use. The two name sets are disjoint,
  /// so (caller, name, type) identifies the site's linkage.
  pub(crate) fn invokehandle_linkage(&mut self, caller: &str, defc: &str, name: &str, type_str: &str) -> Result<(usize, crate::utils::ju4)> {
    match vm!(self, heap).varhandle_link_get(caller, name, type_str) {
      Some(l) => Ok(l),
      None => self.link_invokehandle_call_site(caller, defc, name, type_str),
    }
  }

  /// Enter a linked invokehandle call site in place (HotSpot
  /// TemplateTable::invokehandle / prepare_invoke): the arguments (receiver +
  /// parameters, cat-2 already two slots) are the top of the caller's operand
  /// stack; push the appendix after them — into the frame's extra JSR 292
  /// stack entry (Method::extra_stack_entries) — and enter the adapter with
  /// all of them as its parameters. The running dispatch loop continues in it.
  pub(crate) fn invokehandle_enter(&mut self, adapter: usize, appendix: crate::utils::ju4, type_str: &str) -> Result<()> {
    let total_slots = Self::parse_argument_stack_slots(type_str) + 1;
    let method = unsafe { &*(adapter as *const crate::class_loader::methods::MethodInfo) };
    if method.size_of_parameters() != total_slots + 1 {
      return Err(eyre!("invokehandle{type_str}: adapter {} takes {} slots, site passes {}",
        method.get_name(), method.size_of_parameters(), total_slots + 1));
    }
    self.enter_adapter(method, total_slots, appendix)
  }

  /// Push the appendix behind the `arg_slots` arguments on the operand stack and enter the
  /// adapter (TemplateTable::prepare_invoke).
  pub(crate) fn enter_adapter(&mut self, adapter: *const crate::class_loader::methods::MethodInfo, arg_slots: usize, appendix: crate::utils::ju4) -> Result<()> {
    let frame = self.frames.last_mut().unwrap();
    let top = frame.stack_top;
    if top < frame.stack_start + arg_slots { return Err(eyre!("a linked call: operand stack underflow")); }
    if top >= self.arena.capacity() { return Err(eyre!("StackOverflowError: frame arena exhausted")); }
    frame.stack_top = top + 1;
    self.arena.buf_mut()[top] = types::Slot::obj_ref(appendix);
    self.push_basic_target_ptr_overlap(adapter, arg_slots + 1)?;
    Ok(())
  }

  /// Native-entry form of a linked invokehandle call (reached through
  /// call_native, which expects the callee to have completed): enter the
  /// adapter and run it to completion; its result lands on the caller's stack.
  pub(crate) fn varhandle_invoke_linked(&mut self, adapter: usize, appendix: crate::utils::ju4, type_str: &str) -> Result<Option<types::Slot>> {
    self.invokehandle_enter(adapter, appendix, type_str)?;
    self.run_frame()?;
    Ok(None)
  }

  /// Link one invokehandle call site via the Java linker (HotSpot
  /// LinkResolver::lookup_polymorphic_method → SystemDictionary::
  /// find_method_handle_invoker → MethodHandleNatives.linkMethod) and publish it.
  fn link_invokehandle_call_site(&mut self, caller: &str, defc_name: &str, name: &str, type_str: &str) -> Result<(usize, crate::utils::ju4)> {
    // Build the upcall arguments. Rust-side allocation never collects (GC runs
    // only at safepoint polls); the upcall itself pins its reference args.
    let caller_mirror = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), caller)?.get_ref();
    let defc = vm!(self, heap)
      .get_class_instance(vm_mut!(self, class_loader), defc_name)?
      .get_ref();
    let name_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;
    // fixMethodType resolves a descriptor String against the caller's loader.
    let type_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), type_str)?;
    let appendix_box = vm!(self, heap).alloc_array("java/lang/Object", vec![types::Slot::NONE], 0)?;

    let _scope = self.scratch_scope();
    let box_root = { let i = self.scratch_roots.len(); self.scratch_roots.push(appendix_box); i };

    const REF_INVOKE_VIRTUAL: i32 = 5;
    let member_name = self.call_and_resolve_method_unbox(
      "java/lang/invoke/MethodHandleNatives",
      "linkMethod",
      "(Ljava/lang/Class;ILjava/lang/Class;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/invoke/MemberName;",
      &[
        types::Slot::obj_ref(caller_mirror),
        types::Slot::int(REF_INVOKE_VIRTUAL),
        types::Slot::obj_ref(defc),
        types::Slot::obj_ref(name_ref),
        types::Slot::obj_ref(type_ref),
        types::Slot::obj_ref(appendix_box),
      ],
    )?;
    let member_name = member_name.as_ref();
    if member_name == 0 {
      return Err(eyre!("MethodHandleNatives.linkMethod returned null for {defc_name}.{name}{type_str}"));
    }
    let appendix_box = self.scratch_roots[box_root];

    let (method, appendix) = self.method_and_appendix(member_name, appendix_box)?;
    Ok(vm!(self, heap).varhandle_link_put(caller, name, type_str, method as usize, appendix))
  }
}
