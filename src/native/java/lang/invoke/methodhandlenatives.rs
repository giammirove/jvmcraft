use color_eyre::eyre::{eyre, Result};
use log::{debug, warn};

use crate::{
  class_loader::{class_file::ClassFile, methods::MethodInfo},
  runtime::{
    constants::*,
    errors,
    jvm::*,
    types::{self},
  },
  utils::{classname_to_descriptor, ju1, ju4},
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
    let modifiers = ref_obj.get_field("modifiers").map(|m| m.as_int()).unwrap_or(0);

    let flags = match ref_class.as_str() {
      "java/lang/reflect/Constructor" => {
        MN_IS_CONSTRUCTOR | (REF_NEW_INVOKE_SPECIAL << MN_REFERENCE_KIND_SHIFT)
      }
      // The reference kind comes with its CallInfo.
      "java/lang/reflect/Method" => MN_IS_METHOD | modifiers,
      "java/lang/reflect/Field" => {
        let is_static = (modifiers & 0x0008) != 0;
        let ref_kind = if is_static { REF_GET_STATIC } else { REF_GET_FIELD };
        MN_IS_FIELD | (ref_kind << MN_REFERENCE_KIND_SHIFT) | modifiers
      }
      "java/lang/invoke/MemberName" => {
        // MemberName referee: copy its flags directly (it already has correct ref_kind)
        let existing_flags = ref_obj.get_field("flags")?.as_int();
        if existing_flags != 0 {
          existing_flags as u32 as _
        } else {
          MN_IS_METHOD | (REF_INVOKE_VIRTUAL << MN_REFERENCE_KIND_SHIFT)
        }
      }
      _ => {
        MN_IS_METHOD | (REF_INVOKE_VIRTUAL << MN_REFERENCE_KIND_SHIFT)
      }
    };

    // init_method_MemberName
    if matches!(ref_class.as_str(), "java/lang/reflect/Constructor" | "java/lang/reflect/Method") {
      let slot = ref_obj.get_field("slot")?.as_int() as usize;
      let klass = vm!(self, heap).mirror_klass(clazz_ref)?;
      // SAFETY: classes stay as long as the VM.
      let klass = unsafe { klass.as_ref() }.ok_or_else(|| eyre!("a method of a primitive type"))?;
      let method = klass.methods_ref().method_ptr(slot);
      // Building a vtable can load classes, and so move objects.
      let this = self.gc_root(this_ref);
      let info = self.call_info(method, klass)?;
      return self.init_method_member_name(this.get(), method, info, flags).map(|_| types::Slot::NONE);
    }

    let this = vm!(self, heap).get_obj_view(this_ref)?;
    this.put_field("clazz", types::Slot::obj_ref(clazz_ref))?;
    this.put_field("flags", types::Slot::int(flags))?;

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

  /// MethodHandles::init_method_MemberName, with the reference kind added to `flags`.
  fn init_method_member_name(&mut self, member_name: ju4, method: *const MethodInfo, info: CallInfo, flags: i32) -> Result<()> {
    // SAFETY: as above.
    let mirror = unsafe { &*info.klass }.java_mirror.load(std::sync::atomic::Ordering::Acquire);
    let (member_name, mirror) = if mirror != 0 { (member_name, mirror) } else {
      let member_name = self.gc_root(member_name);
      let mirror = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), unsafe { &*info.klass }.get_name())?.get_ref();
      (member_name.get(), mirror)
    };
    let flags = flags & !(MN_REFERENCE_KIND_MASK << MN_REFERENCE_KIND_SHIFT) | info.ref_kind << MN_REFERENCE_KIND_SHIFT;
    let member_name = vm!(self, heap).get_obj_view(member_name)?;
    member_name.put_field("clazz", types::Slot::obj_ref(mirror))?;
    member_name.put_field("flags", types::Slot::int(flags))?;
    member_name.new_field("vmindex", types::Slot::long(info.index))?;
    member_name.new_field("vmtarget", types::Slot::long(method as i64))?;
    Ok(())
  }

  fn exec_native_get_named_con(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("java/lang/invoke/MethodHandleNatives.getNamedCon() not implemented");
    let _args_array_ref = self.non_null_ref(args.params[1].as_ref())?;

    let _kind = args.params[0].as_int() as usize;

    let ret_value = types::Slot::int(0);
    Ok(ret_value)
  }

  fn exec_native_method_handle_natives_resolve(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("java/lang/invoke/MethodHandleNatives.resolve() not fully implemented");

    let speculative = args.params[3].as_int() != 0;
    let _lookup_mode = args.params[2].as_int();
    let _caller_class_ref = args.params[1].as_ref(); // may be null
    let member_name_ref = args.params[0].as_ref();

    // ── MOVING-GC HANDLE DISCIPLINE (1:1 HotSpot Handles) ──────────────────────
    // This native holds heap oops (member_name / clazz / type / resolved_clazz) as
    // bare Rust locals across calls that run NESTED JAVA and allocate — class init
    // in get_member_name_index_and_flags, alloc_class_obj, resolve_method_type_
    // descriptor, resolve_method_ptr. That nested Java hits a `new*` safepoint poll;
    // if ANOTHER thread's System.gc() is stopping the world (the storm test: 6
    // workers bootstrap while main GCs), the worker parks there, the coordinator
    // evacuates, and these bare locals — which are NOT frame slots (popped at line
    // above) and NOT scanned — are left dangling. On resume the native dereferences
    // them → the lambda-bootstrap-storm SIGSEGV. (Single-threaded never triggers it:
    // no cross-thread coordinator forces a GC mid-native.)
    // FIX: pin each ref on the scratch-root stack (the GC evacuates+updates it in
    // place) and READ IT BACK (scratch_at) after every GC-capable call before use.
    // Manual push + scratch_restore at every return (NOT the GcRoot RAII guard,
    // whose Drop-truncate would corrupt the enclosing invokedynamic bootstrap's
    // scratch LIFO).
    let scratch_entry = self.scratch_mark();
    // `pin!` keeps a ref across a collection, and `cur!` says where it is now.
    macro_rules! pin { ($r:expr) => {{
        let r = $r;
        (r != 0).then(|| { let i = self.scratch_mark(); self.scratch_push(r); i })
    }}; }
    macro_rules! cur { ($p:expr) => { $p.map_or(0, |i| self.scratch_at(i)) }; }

    let mn_i = pin!(member_name_ref);
    let mut member_name_ref = member_name_ref;

    let member_name_obj = vm!(self, heap).get_obj_view(member_name_ref)?;

    // Extract info from MemberName
    let clazz_ref = member_name_obj.get_field("clazz")?.as_ref();
    let name_ref = member_name_obj.get_field("name")?.as_ref();
    let type_ref = member_name_obj.get_field("type")?.as_ref(); // might be Class or MethodType
    let flags = member_name_obj.get_field("flags")?.as_int();
    let cl_i = pin!(clazz_ref);
    let ty_i = pin!(type_ref);

    let clazz_name = vm!(self, heap).mirror_name(clazz_ref)?;
    let name = vm!(self, heap).get_string(name_ref)?;
    // get_classname_from_class_obj / get_string can load classes → refresh.
    let mut type_ref = cur!(ty_i);
    let ref_kind = (flags >> MN_REFERENCE_KIND_SHIFT) & MN_REFERENCE_KIND_MASK;
    // ── Signature-polymorphic methods (1:1 HotSpot MethodHandles::resolve_MemberName) ──
    // A MemberName that is a METHOD on MethodHandle/VarHandle with a
    // signature-polymorphic name (invoke/invokeExact/invokeBasic, linkToStatic/
    // Special/Virtual/Interface, linkToTargetMethod/CallSite, and the VarHandle
    // access ops) is resolved DIRECTLY as an intrinsic — HotSpot does NOT do a
    // class-dictionary lookup for it (the caller's MethodType is synthetic, so no
    // concrete Method* exists). Detect it UP FRONT, before the normal lookup, so we
    // never enter the fragile "recovery" path whose nested Java truncated the
    // scratch-root stack (zeroing the pinned refs → NPE). This is what breaks
    // DirectMethodHandle.makePreparedLambdaForm (linkTo* resolveOrFail) → e.g.
    // Level.<clinit> and the whole java.util.logging Mauve cluster.
    let is_poly = matches!(ref_kind, REF_INVOKE_VIRTUAL | REF_INVOKE_SPECIAL | REF_INVOKE_STATIC)
        && (clazz_name == "java/lang/invoke/MethodHandle" || clazz_name == "java/lang/invoke/VarHandle")
        && crate::native::java::lang::invoke::methodhandle::is_signature_polymorphic_name(&name);
    // LinkResolver::lookup_polymorphic_method: the VM has these itself.
    use super::methodhandle::{basic_type_signature, is_signature_polymorphic_intrinsic};
    if is_poly && clazz_name == "java/lang/invoke/MethodHandle" && is_signature_polymorphic_intrinsic(&name) {
      let is_static = ref_kind == REF_INVOKE_STATIC;
      let descriptor = self.resolve_method_type_descriptor(type_ref)?.as_ref();
      let signature = basic_type_signature(&vm!(self, heap).get_string(descriptor)?, is_static);
      let method = vm!(self, class_loader).method_handle_intrinsic(&name, &signature, is_static)?;
      // SAFETY: a method stays as long as the VM.
      let m = unsafe { &*method };
      self.init_method_member_name(cur!(mn_i), method, CallInfo::direct(m), MN_IS_METHOD | m.get_access_flags() as i32)?;
      let member_name = cur!(mn_i);
      self.scratch_restore(scratch_entry);
      let object = vm!(self, heap).get_obj_view(member_name)?;
      object.put_field("method", types::Slot::NULL)?;
      object.put_field("resolution", types::Slot::NULL)?;
      return Ok(types::Slot::obj_ref(member_name));
    }
    let mut via_polymorphic = false;
    let (member_index, member_modifiers) = if is_poly {
      via_polymorphic = true;
      // HotSpot resolves the polymorphic MemberName against the REAL Method* on
      // MethodHandle/VarHandle (resolve_handle_call / linkTo* lookup) and copies its
      // access_flags into the MemberName. That distinction matters: invoke/invokeExact/
      // invokeBasic are `final native` INSTANCE methods, whereas linkTo* are `static
      // native`. If we blanket-set ACC_STATIC, MemberName.getInvocationType() skips
      // prepending the receiver (see MemberName.java:186) — so the invokeBasic Name's
      // function type comes out one parameter short and InvokerBytecodeGenerator.
      // emitPushArguments indexes MethodType.parameterType OOB while compiling a
      // BoundMethodHandle species LambdaForm (AIOOBE → InternalError). Read the true
      // flags from the loaded class via the canonical erased descriptor. The
      // polymorphic methods all have signature ([Ljava/lang/Object;)Ljava/lang/Object;.
      const POLY_DESC: &str = "([Ljava/lang/Object;)Ljava/lang/Object;";
      let flags = vm!(self, class_loader)
        .get_any_method_ptr_only(clazz_name, &name, POLY_DESC)
        .map(|(_dc, m, _idx)| unsafe { &*m }.get_access_flags())
        .unwrap_or(0x0108); // fallback: ACC_NATIVE|ACC_STATIC (linkTo-shaped)
      (0, flags)
    } else {
      match self.get_member_name_index_and_flags(clazz_name, &name, type_ref, ref_kind as ju1) {
        Ok(res) => res,
        Err(_) => {
          // get_member_name_index_and_flags ran nested Java (may GC) → refresh.
          type_ref = cur!(ty_i);
          if speculative {
            // MHN_resolve_Mem: a failed speculative resolve returns null with no
            // exception (e.g. InvokerBytecodeGenerator.lookupPregenerated asking
            // a $Holder for a signature it does not have — the LambdaForm is
            // then compiled to its own class).
            self.scratch_restore(scratch_entry);
            return Ok(types::Slot::NULL);
          } else if (5..=9).contains(&ref_kind) {
            // HotSpot: resolve MemberName by searching the MethodType's receiver type
            // or interfaces when the declaring class doesn't have the method.
            let type_obj = vm!(self, heap).get_obj_view(type_ref)?;
            let desc_ref = match type_obj.get_classname() {
              "java/lang/String" => type_ref,
              "java/lang/invoke/MethodType" => self.resolve_method_type_descriptor(type_ref)?.as_ref(),
              _ => type_ref,
            };
            let type_str = vm!(self, heap).get_string(desc_ref)?;
            // For interface/virtual calls, try the first parameter type as receiver
            let param_types = crate::utils::get_argument_classnames(&type_str);
            let mut resolved = None;
            if !param_types.is_empty() {
              let receiver_class = crate::utils::descriptor_to_classname(&param_types[0]);
              // Ptr-based lookup (HotSpot Method*): read access_flags through
              // the pinned MethodInfo, no clone. SAFETY: ptr is VM-lifetime stable.
              if let Ok((_dc, m, idx)) = vm!(self, class_loader).get_any_method_ptr_with_index(&receiver_class, &name, &type_str) {
                resolved = Some((idx, unsafe { &*m }.get_access_flags()));
              } else if let Ok((_dc, m, idx)) = vm!(self, class_loader).get_any_method_ptr_only(&receiver_class, &name, &type_str) {
                resolved = Some((idx, unsafe { &*m }.get_access_flags()));
              }
            }
            // Also try searching from clazz_name hierarchy
            if resolved.is_none() {
              if let Ok((_dc, m, idx)) = vm!(self, class_loader).get_any_method_ptr_only(clazz_name, &name, &type_str) {
                resolved = Some((idx, unsafe { &*m }.get_access_flags()));
              }
            }
            match resolved {
              Some(r) => r,
              None => {
                self.pending_exception = Some(self.alloc_exception("java/lang/LinkageError").0);
                self.scratch_restore(scratch_entry);
                return Ok(types::Slot::NONE);
              }
            }
          } else {
            self.pending_exception = Some(self.alloc_exception("java/lang/LinkageError").0);
            self.scratch_restore(scratch_entry);
            return Ok(types::Slot::NONE);
          }
        }
      }
    };

    // The match arms above ran nested Java / method resolution (may GC) → refresh.
    let clazz_ref = cur!(cl_i);

    // Update clazz to the actual declaring class (like HotSpot does).
    // Only update if clazz is java/lang/Object (unresolved MemberName).
    let resolved_clazz_ref = if clazz_name == "java/lang/Object" {
      match name.as_str() {
        "newInvokeSpecial" | "invokeStaticInit" | "invokeStatic" | "invokeVirtual" | "invokeSpecial" | "invokeInterface" | "invokeDirectNew" =>
          vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), "java/lang/invoke/DirectMethodHandle$Holder")?,
        "invoke" | "invokeExact" | "linkToTargetMethod" | "linkToCallSite" =>
          vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), "java/lang/invoke/Invokers$Holder")?,
        _ => clazz_ref,
      }
    } else { clazz_ref };
    // alloc_class_obj (GC-capable) may have moved everything; refresh + pin the
    // freshly-allocated holder mirror (read across resolve_* below).
    type_ref = cur!(ty_i);
    let rc_i = pin!(resolved_clazz_ref);

    // ── Set vmtarget (our Method* analogue), Step B: DIRECT case only ──
    // Mirrors init_method_MemberName's direct_call branch: store the resolved
    // method's stable *const MethodInfo as the `vmtarget` long. The MH
    // interpreter entries (linkToStatic/Special, invokeBasic) deref it and
    // jump — no name re-resolution. Only for invokeStatic(6)/invokeSpecial(7)/
    // newInvokeSpecial(8); virtual(5)/interface(9) come in Steps C/D and keep
    // vmtarget=0 (string fallback) for now. Fields and unresolvable
    // Holder/DMH methods also keep 0.
    // HotSpot MethodHandles::init_method_MemberName stores the resolved
    // Method* for every method kind; virtual/interface selection then starts
    // from it (vmindex = vtable index; the itable index derives from it).
    let vmtarget: i64 = if !via_polymorphic && matches!(ref_kind,
        REF_INVOKE_STATIC | REF_INVOKE_SPECIAL | REF_NEW_INVOKE_SPECIAL
        | crate::runtime::constants::REF_INVOKE_VIRTUAL | crate::runtime::constants::REF_INVOKE_INTERFACE) {
      // Resolve the descriptor string for this MemberName.
      let type_obj_cn = vm!(self, heap).get_obj_view(type_ref)
        .map(|o| o.get_classname().to_string()).unwrap_or_default();
      let desc_ref = if type_obj_cn == "java/lang/invoke/MethodType" {
        self.resolve_method_type_descriptor(type_ref).ok().map(|s| s.as_ref()).unwrap_or(0)
      } else if type_obj_cn == "java/lang/String" {
        type_ref
      } else { 0 };
      let desc = if desc_ref != 0 { vm!(self, heap).get_string(desc_ref).unwrap_or_default() } else { String::new() };
      // resolve_method_type_descriptor (GC-capable) may have moved it → refresh.
      let resolved_clazz_ref = cur!(rc_i);
      let resolve_cn = vm!(self, heap).mirror_name(resolved_clazz_ref).unwrap_or(clazz_name);
      if !desc.is_empty() {
        match vm!(self, class_loader).resolve_method_ptr(resolve_cn, &name, &desc, true) {
          Some(p) => p as i64,
          None => 0,
        }
      } else { 0 }
    } else { 0 };

    let info = if vmtarget == 0 { None } else {
      let resolved = vm!(self, heap).mirror_klass(cur!(rc_i))?;
      // SAFETY: classes stay as long as the VM.
      let resolved = unsafe { resolved.as_ref() }.ok_or_else(|| eyre!("a method of a primitive type"))?;
      let method = vmtarget as *const MethodInfo;
      // SAFETY: a method stays as long as the VM.
      let m = unsafe { &*method };
      if m.is_static() != (ref_kind == REF_INVOKE_STATIC) {
        self.scratch_restore(scratch_entry);
        if speculative { return Ok(types::Slot::NULL); }
        let message = format!("Expected {} method {}.{}{}", if m.is_static() { "instance" } else { "static" }, clazz_name.replace('/', "."), name, m.get_descriptor());
        return Err(eyre!(self.alloc_exception_msg("java/lang/IncompatibleClassChangeError", &message)));
      }
      Some(if ref_kind == REF_INVOKE_SPECIAL { CallInfo::direct(m) } else { self.call_info(method, resolved)? })
    };

    // vmtarget resolution above (resolve_*) is GC-capable → final refresh of all
    // pinned refs before the field writes dereference them.
    member_name_ref = cur!(mn_i); type_ref = cur!(ty_i);
    let resolved_clazz_ref = cur!(rc_i);

    let member_name_obj_mut = vm!(self, heap).get_obj_view(member_name_ref)?;
    member_name_obj_mut.put_field("clazz", types::Slot::obj_ref(resolved_clazz_ref))?;
    member_name_obj_mut.put_field("type", types::Slot::obj_ref(type_ref))?;
    // update flags with member information
    member_name_obj_mut.put_field(
      "flags",
      types::Slot::int(flags | member_modifiers as i32),
    )?;
    member_name_obj_mut.put_field("method", types::Slot::NULL)?;
    // if null, this guy is resolved
    member_name_obj_mut.put_field("resolution", types::Slot::NULL)?;
    member_name_obj_mut.new_field("vmindex", types::Slot::long(member_index as i64))?;
    // vmtarget: our Method* (0 = not direct-resolved → string fallback path).
    member_name_obj_mut.new_field("vmtarget", types::Slot::long(vmtarget))?;
    if let Some(info) = info {
      self.init_method_member_name(member_name_ref, vmtarget as *const MethodInfo, info, flags | member_modifiers as i32)?;
      member_name_ref = cur!(mn_i);
    }

    let ret_value = types::Slot::obj_ref(member_name_ref);
    self.scratch_restore(scratch_entry); // unpin (restore caller/bootstrap scratch)
    Ok(ret_value)
  }

  // this and the return should be similar, but they might differ while dealing with unresolved
  // methods => so I resolve it again to get all important informations
  fn exec_native_get_member_vm_info_method(
    &mut self,
    member_name_ref: ju4,
    clazz_ref: ju4,
    name_ref: ju4,
    type_ref: ju4,
    flags: i32,
    member_class_name: &str,
    member: &str,
  ) -> Result<Vec<types::Slot>> {
    // this is MethodType
    // to be sure we respect jvm internals
    let method_type_str_ref = self.resolve_method_type_descriptor(type_ref)?.as_ref();

    let method_type_str_ref = vm!(self, heap).get_string(method_type_str_ref)?;

    debug!("{} {} {}", member_class_name, member, method_type_str_ref);

    // getMemberVMInfo: we dont need the method to be concrete
    let (_method_real_class_name, _method, method_index) = vm!(self, class_loader)
      .get_any_method_ptr_with_index(member_class_name, member, &method_type_str_ref)
      .or_else(|_| {
        match member {
          "newInvokeSpecial" | "invokeStaticInit" | "invokeStatic" | "invokeVirtual" | "invokeSpecial" | "invokeInterface" =>
            vm!(self, class_loader).get_any_method_ptr_only("java/lang/invoke/DirectMethodHandle$Holder", member, &method_type_str_ref),
          "invoke" | "invokeExact" | "linkToTargetMethod" | "linkToCallSite" =>
            vm!(self, class_loader).get_any_method_ptr_only("java/lang/invoke/Invokers$Holder", member, &method_type_str_ref),
          _ => Err(eyre!("MethodNotFound {} {}", member_class_name, member)),
        }
      })?;

    let slot = vm!(self, heap)
      .alloc_integer( vm_mut!(self, class_loader), method_index)?;

    let member_name_obj = vm!(self, heap).get_obj_view(member_name_ref)?;

    assert!(clazz_ref != 0);
    assert!(name_ref != 0);
    assert!(type_ref != 0);
    // update informations — read access_flags through the pinned Method*.
    member_name_obj.put_field(
      "flags",
      types::Slot::int(flags | unsafe { &*_method }.get_access_flags() as i32),
    )?;

    Ok(vec![types::Slot::obj_ref(slot), types::Slot::obj_ref(member_name_ref)])
  }

  fn exec_native_get_member_vm_info_field(
    &mut self,
    type_ref: ju4,
    member_class_name: &str,
    member: &str,
  ) -> Result<Vec<types::Slot>> {
    // this is Class<T>
    let member_type = vm!(self, heap).mirror_name(type_ref)?;

    let (field_real_class_name, _, field_index) = vm!(self, class_loader).get_field_by_name_with_index(
      member_class_name,
      member,
      &classname_to_descriptor(member_type),
      0,
    )?;

    let slot = vm!(self, heap)
      .alloc_integer( vm_mut!(self, class_loader), field_index)?;

    let target_class = vm!(self, heap)
      .get_class_instance( vm_mut!(self, class_loader), &field_real_class_name)?;
    assert!(target_class.get_classname() == "java/lang/Class");

    Ok(vec![types::Slot::obj_ref(slot), types::Slot::obj_ref(target_class.get_ref())])
  }

  fn exec_native_get_member_vm_info_constructor(
    &mut self,
    member_name_ref: ju4,
    clazz_ref: ju4,
    name_ref: ju4,
    type_ref: ju4,
    flags: i32,
    member_class_name: &str,
    member: &str,
  ) -> Result<Vec<types::Slot>> {
    assert!(member == "<init>");

    // this is MethodType
    // to be sure we respect jvm internals
    let method_type_str_ref = self.resolve_method_type_descriptor(type_ref)?.as_ref();

    let method_type_str_ref = vm!(self, heap).get_string(method_type_str_ref)?;

    debug!("{} {} {}", member_class_name, member, method_type_str_ref);

    // we dont need the method to be concrete
    let (_method_real_class_name, _method, method_index) = vm!(self, class_loader)
      .get_any_method_ptr_with_index(member_class_name, member, &method_type_str_ref)?;

    let slot = vm!(self, heap)
      .alloc_integer( vm_mut!(self, class_loader), method_index)?;

    let member_name_obj = vm!(self, heap).get_obj_view(member_name_ref)?;

    assert!(clazz_ref != 0);
    assert!(name_ref != 0);
    assert!(type_ref != 0);
    // update informations — access_flags through the pinned Method*.
    member_name_obj.put_field(
      "flags",
      types::Slot::int(flags | unsafe { &*_method }.get_access_flags() as i32),
    )?;

    Ok(vec![types::Slot::obj_ref(slot), types::Slot::obj_ref(member_name_ref)])
  }

  fn exec_native_get_member_vm_info(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!(
      "java/lang/invoke/MethodHandleNatives.getMemberVMInfo only works with materialized methods"
    );
    let member_name_ref = args.params[0].as_ref();

    let member_name_obj = vm!(self, heap).get_obj_view(member_name_ref)?;

    let clazz_ref = member_name_obj.get_field("clazz")?.as_ref();

    let name_ref = member_name_obj.get_field("name")?.as_ref(); // may be null if not yet materialized

    let type_ref = member_name_obj.get_field("type")?.as_ref(); // may be null if not yet materialized

    let flags = member_name_obj.get_field("flags")?.as_int();

    if name_ref == 0 {
      return Err(eyre!(errors::InternalError::General(
        "MemberName name is Null (probably not materialized)".to_string()
      )));
    }

    if type_ref == 0 {
      return Err(eyre!(errors::InternalError::General(
        "MemberName type is Null (probably not materialized)".to_string()
      )));
    }

    let member_class_name = vm!(self, heap)
      .get_class_from_class_obj( vm_mut!(self, class_loader), clazz_ref)?
      .get_name()
      .to_owned();

    let member = vm!(self, heap).get_string(name_ref)?;

    debug!(
      "vm member info : {} {} {} {}",
      member_class_name, member, type_ref, flags
    );

    // see reflect.Modifier
    let vm_info_arguments = if Constants::is_method(flags) {
      self.exec_native_get_member_vm_info_method(
        member_name_ref,
        clazz_ref,
        name_ref,
        type_ref,
        flags,
        &member_class_name,
        &member,
      )?
    } else if Constants::is_field(flags) {
      self.exec_native_get_member_vm_info_field(type_ref, &member_class_name, &member)?
    } else if Constants::is_constructor(flags) {
      self.exec_native_get_member_vm_info_constructor(
        member_name_ref,
        clazz_ref,
        name_ref,
        type_ref,
        flags,
        &member_class_name,
        &member,
      )?
    } else {
      return Err(eyre!(errors::InternalError::General(format!(
        "MemberName flag not handled {}",
        flags
      ))));
    };

    let vm_info_array = vm!(self, heap)
      .alloc_array("java/lang/Object", vm_info_arguments, 2)?;

    let ret_slot = types::Slot::obj_ref(vm_info_array);
    Ok(ret_slot)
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
