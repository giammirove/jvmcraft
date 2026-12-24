use crate::{
  class_loader::{class_file::MethodHandleResolved, methods::MethodInfo},
  runtime::{
    constants::*,
    errors,
    jvm::*,
    types::{self},
  },
  utils::{
    classname_to_descriptor, descriptor_to_classname,
    get_parameters_type_descriptor, get_return_type_descriptor, ju1, ju2, ju4,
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

/// True if `name` is a signature-polymorphic method name on MethodHandle/VarHandle
/// (1:1 with HotSpot MethodHandles::signature_polymorphic_name_id). These are
/// resolved directly as native intrinsics — never via a class-dictionary lookup —
/// because the caller's MethodType is synthetic and no concrete Method* exists.
/// Covers the MethodHandle invokers (invoke/invokeExact/invokeBasic), the internal
/// linkers (linkToVirtual/Static/Special/Interface, linkToTargetMethod/CallSite),
/// and the VarHandle access operations (get/set/compareAndSet/... families).
pub(crate) fn is_signature_polymorphic_name(name: &str) -> bool {
  matches!(name,
    // MethodHandle invokers + internal linkers
    "invoke" | "invokeExact" | "invokeBasic"
    | "linkToVirtual" | "linkToStatic" | "linkToSpecial" | "linkToInterface" | "linkToNative"
    | "linkToTargetMethod" | "linkToCallSite"
    // VarHandle access modes (all signature-polymorphic)
    | "get" | "set" | "getVolatile" | "setVolatile"
    | "getAcquire" | "setRelease" | "getOpaque" | "setOpaque"
    | "compareAndSet" | "compareAndExchange"
    | "compareAndExchangeAcquire" | "compareAndExchangeRelease"
    | "weakCompareAndSet" | "weakCompareAndSetPlain"
    | "weakCompareAndSetAcquire" | "weakCompareAndSetRelease"
    | "getAndSet" | "getAndSetAcquire" | "getAndSetRelease"
    | "getAndAdd" | "getAndAddAcquire" | "getAndAddRelease"
    | "getAndBitwiseOr" | "getAndBitwiseOrAcquire" | "getAndBitwiseOrRelease"
    | "getAndBitwiseAnd" | "getAndBitwiseAndAcquire" | "getAndBitwiseAndRelease"
    | "getAndBitwiseXor" | "getAndBitwiseXorAcquire" | "getAndBitwiseXorRelease"
  )
}

use crate::runtime::types::WellKnownField;

pub(crate) static MH_FORM: WellKnownField = WellKnownField::new("java/lang/invoke/MethodHandle", "form");
pub(crate) static LF_VMENTRY: WellKnownField = WellKnownField::new("java/lang/invoke/LambdaForm", "vmentry");
pub(crate) static MN_VMTARGET: WellKnownField = WellKnownField::new("java/lang/invoke/MemberName", "vmtarget");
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

  pub(crate) fn get_member_name_index_and_flags(
    &mut self,
    classname: &str,
    name: &str,
    type_ref: ju4,
    ref_kind: ju1,
  ) -> Result<(i32, ju2)> {
    match ref_kind as i32 {
      REF_GET_FIELD | REF_PUT_FIELD | REF_GET_STATIC | REF_PUT_STATIC => {
        let type_obj_class =
          classname_to_descriptor(vm!(self, heap).mirror_name(type_ref)?);
        let (_, _field, field_index) =
          vm!(self, class_loader)
            .get_field_by_name_with_index(classname, name, &type_obj_class, 0)?;
        Ok((field_index, _field.get_access_flags()))
      }
      REF_INVOKE_VIRTUAL
      | REF_INVOKE_STATIC
      | REF_INVOKE_SPECIAL
      | REF_INVOKE_INTERFACE
      | REF_NEW_INVOKE_SPECIAL => {
        let type_obj = vm!(self, heap).get_obj_view(type_ref)?;
        let method_type_str_ref = match type_obj.get_classname() {
          "java/lang/String" => type_ref,
          "java/lang/invoke/MethodType" => {
            self.resolve_method_type_descriptor(type_ref)?.as_ref()
          }
          _ => panic!(),
        };
        let type_str = vm!(self, heap).get_string(method_type_str_ref)?;

        let result = vm!(self, class_loader)
          .get_any_method_ptr_with_index(classname, name, &type_str);

        match result {
          Ok((_, _method, method_index)) => {
            let flags = unsafe { &*_method }.get_access_flags();
            Ok((method_index, flags))
          }
          // A $Holder without the requested signature is an ordinary miss:
          // InvokerBytecodeGenerator.lookupPregenerated then compiles the
          // LambdaForm to its own class (HotSpot does no Holder special case).
          Err(_) => Err(eyre!("MethodNotFound ({} {} {})", classname, name, type_str)),
        }
      }
      _ => Err(eyre!("Unsupported reference kind: {}", ref_kind)),
    }
  }

  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_lang_invoke_methodhandle(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::IntrinsicFn {
    match (name, type_str) {
      // Native entries (call_native expects the callee to have completed):
      // enter in place exactly as a linked call site does, then run it.
      ("invokeBasic", _) => Self::nat_methodhandle_invoke_basic,
      ("invokeExact" | "invoke", _) => Self::nat_methodhandle_invoke_exact,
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

  /// `("invokeExact" | "invoke", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandle_invoke_exact(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    let caller: &str = self.frames.last()
      .ok_or_else(|| eyre!("MethodHandle.{name}: no caller frame"))?
      .get_classname();
    let caller = unsafe { &*(caller as *const str) };
    let (adapter, appendix) = self.invokehandle_linkage(caller, "java/lang/invoke/MethodHandle", name, type_str)?;
    self.varhandle_invoke_linked(adapter, appendix, type_str)
  }

  /// `( "linkToSpecial" | "linkToVirtual" | "linkToStatic" | "linkToInterface", _, )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_methodhandle_link_to_special(&mut self, _class_name: &str, name: &str, type_str: &str) -> Result<Option<types::Slot>> {
    self.exec_native_link_to(name, type_str)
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
      self.create_method_type(descriptor)?.as_ref()
    } else {
      vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), &descriptor_to_classname(descriptor))?.get_ref()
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

  pub(crate) fn create_method_type(&mut self, method_type: &str) -> Result<types::Slot> {
    debug!("Creating method type");

    let return_type_str = get_return_type_descriptor(method_type);
    let parameter_type_str = get_parameters_type_descriptor(method_type);
    let parameter_types_str = parse_parameter_types(parameter_type_str);

    debug!("MethodType Rtype {}", return_type_str);

    let return_type_class_ref = vm!(self, heap)
      .get_class_instance( vm_mut!(self, class_loader), &return_type_str)?
      .get_ref();

    let mut parameter_type_class_refs: Vec<types::Slot> = vec![];
    for pt in parameter_types_str {
      parameter_type_class_refs.push(types::Slot::obj_ref(
        vm!(self, heap)
          .get_class_instance( vm_mut!(self, class_loader), &descriptor_to_classname(pt))?
          .get_ref(),
      ));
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

  // Extract descriptor string from a MemberName's type field.
  pub(crate) fn resolve_member_name_descriptor(&mut self, vmentry_ref: ju4) -> Result<String> {
    let vmentry_obj = vm!(self, heap).get_obj_view(vmentry_ref)?;
    let type_field = vmentry_obj.get_field("type")?;

    let mt_ref = type_field.as_ref();
    if mt_ref != 0 {
      let mt_obj = vm!(self, heap).get_obj_view(mt_ref)?;
      let mt_classname = mt_obj.get_classname().to_string();

      if mt_classname.contains("MethodType") {
        // Fast path: read cached methodDescriptor string
        if let Ok(slot) = mt_obj.get_field("methodDescriptor") {
          let s_ref = slot.as_ref();
          if s_ref != 0 {
            return vm!(self, heap).get_string(s_ref);
          }
        }
        // Build from rtype/ptypes
        let rtype_ref = mt_obj.get_field("rtype")?.as_ref();
        let rtype_name = vm!(self, heap).mirror_name(rtype_ref)?;
        let ptypes_ref = mt_obj.get_field("ptypes")?.as_ref();
        let ptypes_arr = vm!(self, heap).get_array_view(ptypes_ref)?;
        let mut desc = String::from("(");
        for i in 0..ptypes_arr.len() {
          let pt_ref = ptypes_arr.get(i)?.as_ref();
          if pt_ref != 0 {
            let pt_name = vm!(self, heap).mirror_name(pt_ref)?;
            desc.push_str(&classname_to_descriptor(pt_name));
          }
        }
        desc.push(')');
        desc.push_str(&classname_to_descriptor(rtype_name));
        Ok(desc)
      } else {
        // type field is a Class (field MemberName) — not a method descriptor
        Ok("()Ljava/lang/Object;".to_string())
      }
    } else {
      Ok("()V".to_string())
    }
  }

  /// linkToSpecial/linkToVirtual/linkToStatic/linkToInterface
  /// Last argument is always a MemberName identifying the target method.
  /// Resolve a MemberName's class/name/flags, using the cache when available.
  pub(crate) fn resolve_member_name_cached(&mut self, member_name_ref: ju4) -> Result<ResolvedMemberName> {
    // Fast path: a MemberName is immutable once resolved, so its
    // class/name/descriptor/flags are stable for the life of the object.
    // Cache by member_name_ref to skip the per-call string derivation
    // (get_classname_from_class_obj + get_string + descriptor parse) that
    // dominates MethodHandle-heavy workloads. Mirrors HotSpot caching the
    // resolved Method* in MemberName.vmtarget.
    if let Some(cached) = self.member_name_cache.get(&member_name_ref) {
      return Ok(cached.clone());
    }

    // Slow path: resolve from MemberName object fields, then cache.
    let member = vm!(self, heap).get_obj_view(member_name_ref)?;
    let clazz_ref = member.get_field("clazz")?.as_ref();
    let class_name = vm!(self, heap).mirror_name(clazz_ref)?.to_string();
    let name_ref = member.get_field("name")?.as_ref();
    let name = vm!(self, heap).get_string(name_ref)?;
    let flags_val = member.get_field("flags").unwrap_or(types::Slot::int(0)).as_int();
    let is_field = (flags_val & 0x00040000) != 0;

    let descriptor = self.resolve_member_name_descriptor(member_name_ref)?;

    let resolved = ResolvedMemberName {
      class: std::sync::Arc::from(class_name.as_str()),
      name: std::sync::Arc::from(name.as_str()),
      descriptor: std::sync::Arc::from(descriptor.as_str()),
      flags: flags_val,
      is_field,
    };
    self.member_name_cache.insert(member_name_ref, resolved.clone());
    Ok(resolved)
  }

  /// Interpreter entry of the linkTo* method-handle intrinsics, 1:1 with
  /// methodHandles_zero.cpp (method_handle_entry_linkToStaticOrSpecial /
  /// linkToVirtual / linkToInterface): the trailing MemberName is the top
  /// stack slot; its vmtarget is the resolved Method*; virtual selection
  /// indexes the receiver klass's vtable with vmindex, interface selection
  /// goes through the receiver's itable; then the stack is trimmed to the
  /// target's parameters and the target is entered in place.
  /// `arg_slots` is the call site's parameter slot count (MemberName
  /// included). Ok(false) leaves the stack untouched for the general native
  /// path (bytecode-less or uninitialized targets, NPE, unresolved slots).
  pub(crate) fn link_to_intrinsic(&mut self, kind: u8, arg_slots: usize) -> Result<bool> {
    use crate::class_loader::class_file::{self as cf, MH_LINK_VIRTUAL, MH_LINK_INTERFACE};
    let (top, base) = { let f = self.frames.last().unwrap(); (f.stack_top, f.stack_start) };
    if arg_slots == 0 || top < base + arg_slots { return Ok(false); }
    let mn = self.arena.buf()[top - 1].as_ref();
    if mn == 0 { return Ok(false); }
    // SAFETY: the linkTo* appendix is a MemberName (signature contract).
    // First use resolves the field slot through the object's layout.
    let mn_field = |this: &mut Self, f: &WellKnownField| -> Option<types::Slot> {
      unsafe { f.read_raw(mn) }.or_else(|| vm!(this, heap).get_obj_view(mn).ok().and_then(|v| f.read(&v)))
    };
    let target = match mn_field(self, &MN_VMTARGET) {
      Some(s) if s.as_long() != 0 => s.as_long() as usize as *const MethodInfo,
      _ => return Ok(false),
    };
    // SAFETY: vmtarget is a Box-pinned MethodInfo (set at MemberName resolution).
    let tm = unsafe { &*target };
    let num_args = tm.size_of_parameters();
    if num_args + 1 > arg_slots { return Ok(false); }
    let selected: *const MethodInfo = if kind == MH_LINK_VIRTUAL || kind == MH_LINK_INTERFACE {
      if num_args == 0 { return Ok(false); }
      let recv = self.arena.buf()[top - 1 - num_args].as_ref();
      if recv == 0 { return Ok(false); }
      let k = vm!(self, heap).obj_klass(recv);
      if k.is_null() { return Ok(false); }
      // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
      let k = unsafe { &*k };
      let entry = if kind == MH_LINK_VIRTUAL {
        let vmindex = match mn_field(self, &MN_VMINDEX) { Some(s) => s.as_long(), None => return Ok(false) };
        if vmindex < 0 { return Ok(false); }
        k.vtable.get(vmindex as usize)
      } else {
        // SAFETY: the method and its holder stay as long as the VM.
        k.itable_slot(cf::ItableRef { iface: tm.holder(), index: tm.idnum as u32 }).and_then(|s| k.vtable.get(s))
      };
      match entry {
        Some(e) if e.get_code().is_some() => e.0,
        _ => return Ok(false),
      }
    } else {
      target
    };
    // SAFETY: Box-pinned MethodInfo.
    let m = unsafe { &*selected };
    let is_invoke_basic = m.is_invoke_basic();
    if !is_invoke_basic && (m.is_native() || m.get_code().is_none()) { return Ok(false); }
    let holder = m.holder();
    if holder.is_null() || !unsafe { &*holder }.is_fully_initialized() { return Ok(false); }
    // Pop the MemberName, then trim the stack so the target's parameters are
    // the top (invoke_target: "trim back the stack to put the parameters at
    // the top").
    let params_top = top - 1;
    let drop_count = arg_slots - 1 - num_args;
    if drop_count > 0 {
      let win_start = params_top - num_args;
      self.arena.buf_mut().copy_within(win_start..params_top, win_start - drop_count);
    }
    self.frames.last_mut().unwrap().stack_top = params_top - drop_count;
    if is_invoke_basic { self.invoke_basic_intrinsic(num_args - 1)?; } else { self.push_basic_target_ptr_overlap(selected, num_args)?; }
    Ok(true)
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

  /// Stack entry point for linkTo* native dispatch. Pops the args (and trailing
  /// MemberName) off the operand stack — collapsing each cat-2 (long/double)
  /// param to a single slot — then runs the shared `link_to_core`. The
  /// DMH$Holder fast path bypasses this and calls `link_to_core` directly with
  /// args it already holds (no stack round-trip): see `link_to_with_args`.
  pub(crate) fn exec_native_link_to(&mut self, link_name: &str, arg_type: &str) -> Result<Option<types::Slot>> {
    // `arg_type` params are [linkTo-params..., MemberName]. The MemberName is
    // the single ref slot on top; below it the params sit on the operand stack
    // in RAW layout (cat-2 = 2 slots). Pop the MemberName, then snapshot the
    // param block VERBATIM (no collapse) and hand it to the shared dispatcher
    // along with each param's cat-2 flag. cat2_flags' LAST entry is the
    // MemberName (a ref → cat-1), which we drop with the slot.
    let mut cat2_flags: Vec<bool> = Vec::new();
    crate::utils::for_each_param_cat2(arg_type, |c2| cat2_flags.push(c2));

    // Pop the trailing MemberName (one ref slot) and its flag.
    let member_name_ref = self.pop_member_name()?;
    let param_cat2: &[bool] = if cat2_flags.is_empty() { &cat2_flags[0..0] } else { &cat2_flags[..cat2_flags.len() - 1] };

    // Total raw slots of the params (excluding the MemberName already popped).
    let mut total_param_slots = 0usize;
    for &c2 in param_cat2 { total_param_slots += if c2 { 2 } else { 1 }; }

    // Live-stack overlap (1:1 with Zero): the args are STILL on the operand
    // stack (only the MemberName was popped). For a static/virtual bytecode
    // target we overlap them in place — set_sp + jump — instead of snapshotting
    // into a Vec and copying again into the callee. Falls through to the
    // snapshot path below on any miss. (This native route is cold — a literal
    // MethodHandle.linkTo* call — but it should still match the real JVM.)
    if let Some(r) = self.try_link_to_overlap_live(link_name, member_name_ref, total_param_slots)? {
      return Ok(r);
    }

    // Snapshot the raw param window off the top of the operand stack and trim
    // the stack down to it (the args are CONSUMED — the dispatcher pushes a
    // fresh callee frame; matching the old pop-everything behavior).
    let raw_params: Vec<types::Slot> = {
      let frame = self.frames.last().unwrap();
      if frame.stack_top < frame.stack_start + total_param_slots {
        return Err(eyre!("exec_native_link_to: stack underflow"));
      }
      let start = frame.stack_top - total_param_slots;
      let buf = self.arena.buf();
      buf[start..start + total_param_slots].to_vec()
    };
    self.frames.last_mut().unwrap().stack_top -= total_param_slots;

    let ret_is_void = crate::utils::return_is_void(arg_type);
    let ret_is_cat2 = crate::utils::return_is_cat2(arg_type);
    self.link_to_dispatch(link_name, member_name_ref, &raw_params, param_cat2, ret_is_void, ret_is_cat2)
  }

  #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
  pub(crate) fn exec_native_link_to_native(&mut self, descriptor: &str) -> Result<Option<types::Slot>> {
    let parameters = parse_parameter_types(get_parameters_type_descriptor(descriptor));
    if parameters.len() < 2 || parameters[0] != "J" {
      return Err(eyre!("invalid linkToNative signature: {descriptor}"));
    }
    let mut values = Vec::with_capacity(parameters.len());
    for parameter in parameters.iter().rev() {
      let value = if *parameter == "J" || *parameter == "D" {
        self.pop_stack_cat2()?
      } else {
        self.pop_stack()?
      };
      values.push(value.0);
    }
    values.reverse();
    let entry_point_ref = *values.last().unwrap();
    let entry_point = vm!(self, heap).get_obj_view(entry_point_ref)?;
    let stub = entry_point.get_field("downcallStubAddress")?.as_long();
    let captured_state_mask = crate::native::foreign::stub_mask(stub)?;
    let (native_args_start, errno_address) = if captured_state_mask & 4 != 0 {
      if parameters.len() < 3 || parameters[1] != "J" {
        return Err(eyre!("invalid foreign captured state argument"));
      }
      (2, Some(values[1]))
    } else { (1, None) };
    let return_type = descriptor.split_once(')').unwrap().1;
    let result = unsafe {
      crate::native::foreign::call(values[0], &parameters[native_args_start..parameters.len() - 1],
                                   &values[native_args_start..values.len() - 1], return_type,
                                   errno_address)?
    };
    let slot = types::Slot(result);
    match return_type {
      "V" => {}
      "J" | "D" => self.push_stack_cat2(slot)?,
      _ => self.push_stack(slot)?,
    }
    Ok(None)
  }

  #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
  pub(crate) fn exec_native_link_to_native(&mut self, _: &str) -> Result<Option<types::Slot>> {
    Err(eyre!("foreign downcalls are unavailable on this platform"))
  }

  /// Live-stack overlap for the operand-stack-native linkTo* route (a literal
  /// `MethodHandle.linkTo*` call, where the MemberName was the top stack slot
  /// and is already popped). The `total_param_slots` args are STILL the live
  /// operand-stack top in RAW layout. For a static/virtual bytecode target we
  /// overlap them in place (set_sp + jump) — 1:1 with HotSpot Zero — instead of
  /// snapshotting into a Vec and copying again into the callee.
  ///
  /// Unlike the DMH-holder routes there is NO DMH self below the args: the
  /// stack top is exactly the linkTo param block. For linkToStatic/Special the
  /// window is the target's `size_of_parameters` (the last that-many slots —
  /// HotSpot trims to the target's params, dropping any extra leading receiver).
  /// For linkToVirtual the window is `[receiver, params...]` selected on the
  /// receiver's actual-class vtable[vmindex].
  ///
  /// Returns Ok(Some(None)) if it overlapped, Ok(None) to fall back to the
  /// snapshot path. Conservative: any miss falls through.
  ///
  /// PRECONDITION (overlap invariant): heap reads + class_loader lookup + atomic
  /// init-flag load only; no frame-arena allocation before the overlap push.
  fn try_link_to_overlap_live(
    &mut self,
    link_name: &str,
    member_name_ref: ju4,
    total_param_slots: usize,
  ) -> Result<Option<Option<types::Slot>>> {
    let resolved = self.resolve_member_name_cached(member_name_ref)?;
    if resolved.is_field || &*resolved.name == "<init>" || &*resolved.name == "newInvokeSpecial" {
      return Ok(None);
    }

    // Resolve the target *const MethodInfo by route, heap-reads only.
    let mptr: *const crate::class_loader::methods::MethodInfo = match link_name {
      "linkToStatic" | "linkToSpecial" => {
        let vmtarget = vm!(self, heap).get_obj_view(member_name_ref).ok()
          .and_then(|mn| mn.get_field("vmtarget").ok())
          .map(|s| s.as_long())
          .unwrap_or(0);
        if vmtarget == 0 { return Ok(None); }
        vmtarget as usize as *const crate::class_loader::methods::MethodInfo
      }
      "linkToVirtual" => {
        // Receiver is the deepest arg = stack_top - total_param_slots.
        if total_param_slots == 0 { return Ok(None); }
        let recv_ref = {
          let frame = self.frames.last().unwrap();
          if frame.stack_top < frame.stack_start + total_param_slots { return Ok(None); }
          self.arena.buf()[frame.stack_top - total_param_slots].as_ref()
        };
        if recv_ref == 0 { return Ok(None); }
        let vmindex = vm!(self, heap).get_obj_view(member_name_ref).ok()
          .and_then(|mn| mn.get_field("vmindex").ok())
          .map(|s| s.as_long())
          .unwrap_or(-1);
        if vmindex < 0 { return Ok(None); }
        let recv_class = vm!(self, heap).get_obj_view(recv_ref)?.get_classname().to_string();
        match vm!(self, class_loader).get(&recv_class).ok()
          .and_then(|cf| cf.vtable.get(vmindex as usize))
          .filter(|e| e.get_name() == &*resolved.name && e.get_code().is_some())
          .map(|e| e.0)
        {
          Some(p) => p,
          None => return Ok(None),
        }
      }
      _ => return Ok(None), // linkToInterface (itable) keeps the snapshot path
    };

    // SAFETY: mptr is a stable Box-pinned *const MethodInfo (vmtarget set at
    // resolve time, or the receiver-class vtable entry); its holder ClassFile
    // (owning the code) is Box-pinned.
    let method: &crate::class_loader::methods::MethodInfo = unsafe { &*mptr };
    if method.is_native() || method.get_code().is_none() { return Ok(None); }
    let holder = method.holder();
    if holder.is_null() || !unsafe { &*holder }.is_fully_initialized() { return Ok(None); }

    // Window = the target's param block, with the receiver of an instance
    // method. Must fit on the stack.
    let window_len = method.size_of_parameters();
    if window_len > total_param_slots { return Ok(None); }
    // Null receiver: the general path raises the NullPointerException.
    if !method.is_static() {
      let top = self.frames.last().unwrap().stack_top;
      if self.arena.buf()[top - window_len].as_ref() == 0 { return Ok(None); }
    }
    let drop_count = total_param_slots - window_len; // extra leading receiver (static), else 0
    if drop_count > 0 {
      // Shift the window down over the dropped leading slots (small memmove,
      // NOT an arg copy), then trim sp, leaving the target's params as the top.
      let frame = self.frames.last().unwrap();
      let stack_top = frame.stack_top;
      let win_start = stack_top - window_len;
      let buf = self.arena.buf_mut();
      buf.copy_within(win_start..stack_top, win_start - drop_count);
      self.frames.last_mut().unwrap().stack_top -= drop_count;
    }
    self.invoke_basic_target_ptr_overlap(mptr, window_len)?;
    Ok(Some(None))
  }

  /// Step 2 (LINKTO_RAW_STACK_PLAN): raw-verbatim linkToVirtual dispatch.
  ///
  /// Like the linkToStatic case (try_link_to_static_raw), the hot linkToVirtual
  /// path reaches here via link_to_with_args, where `holder_args` is in RAW
  /// operand-stack layout (cat-2 = 2 slots): `holder_args[0]` is the DMH self,
  /// `holder_args[1..]` is `[receiver, real-params...]` — exactly the vtable
  /// target's instance parameter block (receiver included).
  ///
  /// The receiver is `holder_args[1]` (the deepest real arg = HotSpot Zero's
  /// STACK_OBJECT(-numArgs)). We resolve the target on the receiver's actual
  /// class vtable by the MemberName's vmindex, then push the callee frame
  /// copying that raw `[receiver, params...]` window verbatim — no collapse, no
  /// re-expand (the 1:1 analogue of Zero's vtable.method_at(vmindex) →
  /// invoke_target with the stack trimmed to the args).
  ///
  /// Returns Ok(true) when handled, Ok(false) to fall back to the collapsed
  /// path. Conservative: any missing piece (no vmindex, no cached method_ptr,
  /// name mismatch, native target, null/absent receiver) falls through.
  fn try_link_to_virtual_raw(&mut self, member_name_ref: ju4, raw: &[types::Slot]) -> Result<bool> {
    let resolved = self.resolve_member_name_cached(member_name_ref)?;
    if resolved.is_field || &*resolved.name == "<init>" { return Ok(false); }
    // `raw` is the linkTo param block in RAW layout: [receiver, params...]
    // (receiver = the deepest arg = HotSpot Zero's STACK_OBJECT(-numArgs)).
    if raw.is_empty() { return Ok(false); }
    let recv_ref = raw[0].as_ref();
    if recv_ref == 0 { return Ok(false); }

    // vmindex is the receiver-class vtable slot (set at resolve time for
    // REF_INVOKE_VIRTUAL via resolve_vtable_slot — see
    // get_member_name_index_and_flags). Negative means not a vtable method
    // (final/private/static) — those keep the slow path.
    let vmindex = vm!(self, heap).get_obj_view(member_name_ref).ok()
      .and_then(|mn| mn.get_field("vmindex").ok())
      .map(|s| s.as_long())
      .unwrap_or(-1);
    if vmindex < 0 { return Ok(false); }

    // Receiver's actual class drives virtual selection (Zero: receiver->klass()).
    let recv_k = vm!(self, heap).obj_klass(recv_ref);
    if recv_k.is_null() { return Ok(false); }
    // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
    let mptr = unsafe { &*recv_k }.vtable.get(vmindex as usize)
      .filter(|e| e.get_name() == &*resolved.name && e.get_code().is_some())
          .map(|e| e.0);
    let mptr = match mptr { Some(p) => p, None => return Ok(false) };

    // SAFETY: method_ptr is a stable Box-pinned *const MethodInfo from the
    // receiver-class vtable (loader.rs build_vtable). Native targets need
    // restore_stack (collapsed path); fall through for those.
    let method: &crate::class_loader::methods::MethodInfo = unsafe { &*mptr };
    if method.is_native() || method.get_code().is_none() { return Ok(false); }
    // The verbatim window must be exactly the target's instance param block
    // ([this] + size_of_parameters). Guard the length so a mis-sized vmindex /
    // erased descriptor can't push a misaligned frame — fall through if not.
    let want = 1 + crate::utils::total_param_slots(method.get_descriptor());
    if raw.len() != want { return Ok(false); }

    self.invoke_basic_target_ptr(mptr, raw)?;
    Ok(true)
  }

  /// Single linkTo* dispatch front door, on RAW args (the only representation —
  /// HotSpot keeps args raw on the operand stack and never reshapes them).
  /// `raw_params` is the linkTo descriptor's parameter block in raw layout
  /// (cat-2 = 2 slots; receiver included for virtual/special; DMH self and
  /// MemberName excluded). `param_cat2[i]` is the cat-2 flag of logical param i,
  /// supplied by the caller so the cold-path collapse needs no descriptor
  /// re-parse and no stride guessing.
  ///
  /// Tries the raw-verbatim fast paths (static→bytecode, virtual→vtable),
  /// pushing the callee frame with the args copied as-is (1:1 with Zero's stack
  /// trim + jump). Only when those don't apply (native target, <init>/ctor,
  /// interface, unresolved) does it COLLAPSE once to the logical layout and run
  /// the cold materialized `link_to_core` — the analogue of HotSpot resolving
  /// the MemberName and making a generic JavaCall through the slow interpreter.
  fn link_to_dispatch(
    &mut self,
    link_name: &str,
    member_name_ref: ju4,
    raw_params: &[types::Slot],
    param_cat2: &[bool],
    ret_is_void: bool,
    ret_is_cat2: bool,
  ) -> Result<Option<types::Slot>> {
    // Zero: linkToStatic and linkToSpecial share method_handle_entry_linkToStaticOrSpecial.
    if (link_name == "linkToStatic" || link_name == "linkToSpecial")
      && self.try_link_to_static_raw(member_name_ref, raw_params, link_name == "linkToSpecial")? {
      return Ok(None);
    }
    if link_name == "linkToVirtual" && self.try_link_to_virtual_raw(member_name_ref, raw_params)? {
      return Ok(None);
    }
    // Cold path: collapse raw → logical (1 slot/cat-2) using the supplied
    // cat-2 flags (no stride guessing), then run the materialized dispatch.
    let mut args: Vec<types::Slot> = Vec::with_capacity(param_cat2.len());
    let mut slot_idx = 0usize;
    for &c2 in param_cat2 {
      if slot_idx >= raw_params.len() { break; }
      args.push(raw_params[slot_idx]);
      slot_idx += if c2 { 2 } else { 1 };
    }
    self.link_to_core(link_name, member_name_ref, args, ret_is_void, ret_is_cat2)
  }

  /// Step 1 (LINKTO_RAW_STACK_PLAN): raw-verbatim linkToStatic dispatch.
  ///
  /// On the hot DMH$Holder fast path, `holder_args` arrives in RAW
  /// operand-stack layout (cat-2 = 2 slots); `holder_args[0]` is the DMH self
  /// and `holder_args[1..]` is exactly the target's parameter block. The
  /// collapsed path (`link_to_with_args` → `link_to_core` vmtarget-fast →
  /// `invoke_target_ptr` → `push_frame_expanding_inner`) collapses each cat-2
  /// arg to one slot then immediately re-EXPANDS it back to raw in the callee
  /// locals — pure churn the profile flagged (str-map probe).
  ///
  /// This pushes the target frame copying the raw param block VERBATIM (the 1:1
  /// analogue of HotSpot Zero trimming the operand stack to the target's params
  /// and jumping — args never move/reshape; methodHandles_zero.cpp). The raw
  /// window is the LAST `size_of_parameters` slots of `holder_args`, which drops
  /// both the DMH self and any extra leading receiver — exactly HotSpot's
  /// `set_sp` trim (plan §4: compute the window from the TARGET's param count).
  ///
  /// Returns Ok(true) if handled (return value already on the operand stack via
  /// the callee's RETURN), Ok(false) to fall back to the collapsed path. Scoped
  /// to linkToStatic→static bytecode methods (the whole concat hot path); every
  /// other variant/target keeps the collapsed path for now.
  fn try_link_to_static_raw(&mut self, member_name_ref: ju4, raw_params: &[types::Slot], special: bool) -> Result<bool> {
    let resolved = self.resolve_member_name_cached(member_name_ref)?;
    if resolved.is_field { return Ok(false); }
    // A static-kind <init>/newInvokeSpecial MemberName needs the cold ctor
    // path in link_to_core. linkToSpecial <init> is an ordinary vmtarget call
    // on the already-allocated receiver.
    if !special && (&*resolved.name == "<init>" || &*resolved.name == "newInvokeSpecial") { return Ok(false); }
    let vmtarget = vm!(self, heap).get_obj_view(member_name_ref).ok()
      .and_then(|mn| mn.get_field("vmtarget").ok())
      .map(|s| s.as_long())
      .unwrap_or(0);
    if vmtarget == 0 { return Ok(false); }
    let mptr = vmtarget as usize as *const crate::class_loader::methods::MethodInfo;
    // SAFETY: vmtarget is a stable Box-pinned *const MethodInfo set at resolve
    // time. Its holder ClassFile (owning the code) is also
    // Box-pinned.
    let method: &crate::class_loader::methods::MethodInfo = unsafe { &*mptr };
    // linkToStatic → static target; linkToSpecial → instance target whose
    // window includes the receiver. A native target needs restore_stack (the
    // collapsed cold path handles it).
    if method.is_static() == special || method.is_native() || method.get_code().is_none() {
      return Ok(false);
    }
    // `raw_params` is the linkTo param block in RAW layout, which for
    // linkToStatic includes a possible leading receiver (the DMH/static
    // call-site shape). The verbatim window is the LAST size_of_parameters
    // slots — dropping any extra leading receiver, exactly HotSpot Zero's
    // set_sp trim computed from the TARGET's param count.
    let target_slots = crate::utils::total_param_slots(method.get_descriptor()) + special as usize;
    if raw_params.len() < target_slots { return Ok(false); }
    let raw = &raw_params[raw_params.len() - target_slots..];
    // Null receiver: the cold path raises the NullPointerException.
    if special && raw[0].as_ref() == 0 { return Ok(false); }
    // Verbatim copy-push: the raw param block becomes the callee's first locals
    // as-is (no expansion). The callee's RETURN lands its result on the current
    // frame's operand stack (do_return! pushes per the target's return width,
    // which equals the call-site width under basic-type erasure).
    self.invoke_basic_target_ptr(mptr, raw)?;
    Ok(true)
  }

  /// COLD linkTo* dispatch — the materialized "slow interpreter" path, reached
  /// from `link_to_dispatch` only when the raw-verbatim fast paths don't apply
  /// (native target, <init>/ctor, interface, unresolved). `args` is the
  /// COLLAPSED param vector (1 slot per cat-2, receiver included where
  /// applicable, MemberName excluded) — collapsed once by `link_to_dispatch`.
  /// `ret_is_void`/`ret_is_cat2` describe the call-site return type for pushing
  /// the result. Mirrors HotSpot resolving the MemberName and making a generic
  /// JavaCall (methodHandles_zero.cpp linkTo* + the slow CallInfo path).
  fn link_to_core(
    &mut self,
    link_name: &str,
    member_name_ref: ju4,
    mut args: Vec<types::Slot>,
    ret_is_void: bool,
    ret_is_cat2: bool,
  ) -> Result<Option<types::Slot>> {
    let resolved = self.resolve_member_name_cached(member_name_ref)?;
    let class_name = resolved.class;
    let name = resolved.name;
    let flags_val = resolved.flags;
    let is_field = resolved.is_field;

    if is_field {
      let ref_kind = (flags_val >> 24) & 0x0F;
      if ref_kind == 3 || ref_kind == 1 { // REF_putField=3, REF_getField=1
        // Use the field's DECLARING class (the MemberName's clazz == class_name)
        // so shadowed fields (same name at two class levels) resolve to the
        // correct slot — name-only lookup always picks the most-derived field.
        // This is the reflective Field.get/set path (MethodHandleAccessorFactory
        // -> unreflectField -> a getField/putField DirectMethodHandle).
        if args.len() >= 2 {
          // putField: args = [obj, value]
          let obj_ref = args[0].as_ref();
          let value = args[1];
          vm!(self, heap).get_obj_view(obj_ref)?.put_field_declaring(&name, value, &class_name)?;
          self.push_stack(types::Slot::NULL)?;
          return Ok(Some(types::Slot::NULL));
        } else if args.len() == 1 {
          // getField: args = [obj]
          let obj_ref = args[0].as_ref();
          let value = vm!(self, heap).get_obj_view(obj_ref)?.get_field_declaring(&name, &class_name)?;
          let ret_slot = value;
          self.push_stack(value)?;
          return Ok(Some(ret_slot));
        }
      } else if ref_kind == 4 || ref_kind == 2 { // REF_putStatic=4, REF_getStatic=2
        if ref_kind == 4 && !args.is_empty() {
          // putStatic: args = [value]
          let value = args[0];
          vm!(self, class_loader).get_mut(&class_name)?.put_static_field(&name, value)?;
          self.push_stack(types::Slot::NULL)?;
          return Ok(Some(types::Slot::NULL));
        } else {
          // getStatic
          let value = vm!(self, class_loader).get_static_field(&class_name, &name)?;
          let ret_slot = value;
          self.push_stack(value)?;
          return Ok(Some(ret_slot));
        }
      }
    }
    let descriptor = resolved.descriptor;

    // Strip extra receiver arg when calling a static method via linkToStatic.
    // For linkToVirtual/Special/Interface, args[0] IS the receiver needed for virtual dispatch.
    if !args.is_empty() && link_name == "linkToStatic" {
      // Count params allocation-free (was get_argument_classnames(..).len(),
      // which built a throwaway Vec<String> on every linkToStatic call).
      let mut expected_params = 0usize;
      crate::utils::for_each_param_cat2(&descriptor, |_| expected_params += 1);
      if args.len() > expected_params && &*name != "<init>" {
        args.remove(0);
      }
    }

    // NOTE: HotSpot linkTo* never receives packed Object[] args — individual args are
    // always on the stack. If args.len() < expected, it's a bug in our arg passing, not
    // something to paper over by spreading an array.

    // Args were already popped with correct types from the linkTo descriptor (lines above).
    // Do NOT unbox here — the values are raw primitives (e.g., Slot::int(54)), not boxed
    // objects. Calling unbox_if_needed on a raw int would misinterpret the int value as a
    // heap reference, corrupting the argument when the ref happens to point to an Integer.

    // HotSpot Zero: methodHandles_zero.cpp#L158-L232
    // linkToVirtual/linkToInterface resolve on receiver's actual class via vtable/itable.
    let resolve_class: std::sync::Arc<str> = if (link_name == "linkToVirtual" || link_name == "linkToInterface") && !args.is_empty() {
      let rcv_ref = args[0].as_ref();
      if rcv_ref != 0 {
        std::sync::Arc::from(vm!(self, heap).get_obj_view(rcv_ref)?.get_classname())
      } else { class_name.clone() }
    } else { class_name.clone() };

    // NOTE: the hot linkToStatic/linkToSpecial→bytecode and linkToVirtual→
    // vtable cases are handled BEFORE this function, on RAW args, by
    // try_link_to_static_raw / try_link_to_virtual_raw (called from
    // link_to_with_args). Only COLD traffic reaches here — native targets,
    // <init>/ctor, interface, and any fast-path fallthrough — so this function
    // is the single collapsed/materialized "slow interpreter" path (1:1 with
    // HotSpot resolving the MemberName and making a generic JavaCall). It used
    // to ALSO carry collapsed vmtarget/vtable fast-path copies of that hot
    // dispatch; those were removed (duplicate of the raw fast paths) and their
    // cold traffic now flows through call_and_resolve_method below, which
    // resolves the same target by name and handles bytecode AND native.

    // Hot path: call directly with `args` by reference — no clone. The
    // `or_else` fallback (newInvokeSpecial / <init> / MethodNotFound retry)
    // is cold and rare, so we only clone `args` there, lazily. Previously
    // this site eagerly built TWO full Vec clones (args2 + args_slots) on
    // every linkTo* call — pure waste on the concat/MH hot path, which the
    // profiler showed dominating String-key HashMap workloads.
    let ret = self.call_and_resolve_method(&resolve_class, &name, &descriptor, &args)
      .or_else(|e| {
        let args2 = args.clone();
        // If the method executed but threw a Java exception, propagate it — don't mask as MethodNotFound.
        if e.downcast_ref::<crate::runtime::errors::PendingException>().is_some() {
          return Err(e);
        }
        // For newInvokeSpecial or <init>, implement constructor dispatch
        if &*name == "newInvokeSpecial" || &*name == "<init>" {
          if &*name == "<init>" && link_name != "linkToStatic" {
            let actual_class = vm!(self, heap).get_obj_view(args2[0].as_ref())?.get_classname().to_string();
            let (rc, m, _) = vm!(self, class_loader).get_any_method_ptr_only(&actual_class, "<init>", &descriptor)?;
            let desc = unsafe { &*m }.get_descriptor().to_string();
            return self.call_and_resolve_method_unbox(&rc, "<init>", &desc, &args2);
          }
          // Pin the freshly-allocated instance across EVERY subsequent Java call
          // (constructorMethod resolution, method-type descriptor resolution, and
          // the <init> invocation all run bytecode → a GC can move new_obj). A bare
          // ju4 would be returned/passed stale. 1:1 with HotSpot holding the new oop
          // in a Handle across the constructor. Read the current address via get().
          let new_obj0 = self.call_and_resolve_method_unbox(
            "java/lang/invoke/DirectMethodHandle", "allocateInstance",
            "(Ljava/lang/Object;)Ljava/lang/Object;", &[args2[0]])?;
          let new_obj_root = self.gc_root(new_obj0.as_ref());
          let mn = self.call_and_resolve_method_unbox(
            "java/lang/invoke/DirectMethodHandle", "constructorMethod",
            "(Ljava/lang/Object;)Ljava/lang/Object;", &[args2[0]])?;
          let mn_ref = mn.as_ref();
          let mn_obj = vm!(self, heap).get_obj_view(mn_ref)?;
          let ctor_clazz_ref = mn_obj.get_field("clazz")?.as_ref();
          let ctor_class = vm!(self, heap).mirror_name(ctor_clazz_ref)?;
          let ctor_type_ref = mn_obj.get_field("type")?;
          let mt_ref = ctor_type_ref.as_ref();
          let ctor_desc = if mt_ref != 0 {
            let desc_ref = self.resolve_method_type_descriptor(mt_ref)?.as_ref();
            vm!(self, heap).get_string(desc_ref)?
          } else { "()V".to_string() };
          // Re-read new_obj through the root: it may have moved during the calls above.
          let mut ctor_args: Vec<types::Slot> = vec![types::Slot::obj_ref(new_obj_root.get())];
          ctor_args.extend(args2[1..].iter().copied());
          self.call_and_resolve_method_unbox(ctor_class, "<init>", &ctor_desc, &ctor_args)?;
          // And again after the ctor ran (another GC point) for the returned ref.
          return Ok(types::Slot::obj_ref(new_obj_root.get()));
        }
        // Like HotSpot vmtarget: MemberName is already resolved, so find the method
        // by name + param count (descriptor may be erased to Object).
        if let Ok((rc, m, _)) = vm!(self, class_loader).get_any_method_ptr_only(&resolve_class, &name, &descriptor) {
          let desc = unsafe { &*m }.get_descriptor().to_string();
          return self.call_and_resolve_method_unbox(&rc, &name, &desc, &args2);
        }
        // Other Holder methods: try the correct Holder class
        let holder = match &*name {
          "invokeStaticInit" | "invokeStatic" | "invokeVirtual" | "invokeSpecial" | "invokeSpecialIFC" | "invokeInterface" | "invokeDirectNew" =>
            "java/lang/invoke/DirectMethodHandle$Holder",
          "invoke" | "invokeExact" | "linkToTargetMethod" | "linkToCallSite" =>
            "java/lang/invoke/Invokers$Holder",
          _ => return Err(eyre!("MethodNotFound {} {} {}", class_name, name, descriptor)),
        };
        self.call_and_resolve_method_unbox(holder, &name, &descriptor, &args2)
      })?;

    // Push the return value per the call-site return descriptor (precomputed
    // by the caller; allocation-free).
    if ret_is_void {
      return Ok(None);
    }
    if ret_is_cat2 {
      self.push_stack_cat2(ret)?;
      return Ok(Some(ret));
    }
    self.push_stack(ret)?;
    Ok(Some(ret))
  }


}
