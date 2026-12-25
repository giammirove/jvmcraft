//! Constants and call sites that a bootstrap method makes: CONSTANT_Dynamic and
//! invokedynamic (HotSpot's BootstrapInfo and SystemDictionary::invoke_bootstrap_method).

use crate::class_loader::class_file::{CachedMethodCode, CallSiteLink, ClassFile, ResolutionError, ResolvedCallSite};
use crate::class_loader::constant_pool::CpInfoInfoEnum;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::jvm::*;
use crate::runtime::{errors, types};
use crate::utils::{ju2, ju4};
use color_eyre::eyre::{eyre, Result};

/// What linkDynamicConstant and linkCallSite have in common: the caller, the bootstrap
/// method, name, type and static arguments.
type BootstrapArguments = [types::Slot; 5];

impl JavaThread {
  pub(crate) fn resolve_bootstrap_argument(&mut self, classname: &str, index: ju2) -> Result<types::Slot> {
    let cpinfo = vm!(self, class_loader)
      .get(classname)?
      .resolve_index(index)?
      .clone();
    if matches!(cpinfo.get_info(), CpInfoInfoEnum::MethodHandle(_) | CpInfoInfoEnum::Class(_)) {
      // SAFETY: classes stay as long as the VM.
      let holder = unsafe { &*(vm!(self, class_loader).get(classname)? as *const crate::class_loader::class_file::ClassFile) };
      self.klass_at(holder, index)?;
    }
    match cpinfo.get_info() {
      CpInfoInfoEnum::MethodHandle(_) => {
        if let Some(&known) = vm!(self, class_loader).get(classname)?.resolved_references.get(index as usize).and_then(|c| c.get()) { return Ok(types::Slot::obj_ref(known)); }
        let method_handle_resolved = vm!(self, class_loader).resolve_method_handle(classname, index)?;
        let handle = self.create_method_handle(classname, method_handle_resolved)?.as_ref();
        let class = vm!(self, class_loader).get(classname)?;
        class.set_resolved_reference(index as usize, handle);
        Ok(types::Slot::obj_ref(*class.resolved_references.get(index as usize).and_then(|c| c.get()).unwrap_or(&handle)))
      }
      CpInfoInfoEnum::MethodType(_) => {
        let method_type_resolved = vm!(self, class_loader).resolve_method_type(classname, index)?;
        self.create_method_type(classname, &method_type_resolved)
      }
      CpInfoInfoEnum::String(info) => {
        let string = vm!(self, class_loader)
          .resolve_string(classname, info.get_string_index())?;
        let r = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &string)?;
        Ok(types::Slot::obj_ref(r))
      }
      CpInfoInfoEnum::Integer(info) => {
        let r = vm!(self, heap).alloc_integer(vm_mut!(self, class_loader), info.int())?;
        Ok(types::Slot::obj_ref(r))
      }
      CpInfoInfoEnum::Long(info) => {
        let obj_ref = self.new_instance("java/lang/Long")?;
        vm!(self, heap).get_obj_view(obj_ref)?.put_field("value", types::Slot::long(info.value() as i64))?;
        Ok(types::Slot::obj_ref(obj_ref))
      }
      CpInfoInfoEnum::Float(info) => {
        let obj_ref = self.new_instance("java/lang/Float")?;
        vm!(self, heap).get_obj_view(obj_ref)?.put_field("value", types::Slot::float(info.float()))?;
        Ok(types::Slot::obj_ref(obj_ref))
      }
      CpInfoInfoEnum::Double(info) => {
        let obj_ref = self.new_instance("java/lang/Double")?;
        vm!(self, heap).get_obj_view(obj_ref)?.put_field("value", types::Slot::double(f64::from_bits(info.value())))?;
        Ok(types::Slot::obj_ref(obj_ref))
      }
      CpInfoInfoEnum::Class(_) => {
        let class_name = vm!(self, class_loader).get(classname)?.resolve_class_name(index)?;
        let r = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &class_name)?;
        Ok(types::Slot::obj_ref(r))
      }
      // A condy static argument is passed as its resolved value, boxed for a
      // primitive type (ConstantPool::copy_bootstrap_arguments_at, box=true).
      CpInfoInfoEnum::Dynamic(_) => {
        Ok(types::Slot::obj_ref(self.resolve_dynamic_constant_oop(classname, index)?))
      }
      _ => Err(eyre!(errors::InternalError::General(format!(
        "Bootstrap argument not supported: {}",
        cpinfo.get_info()
      )))),
    }
  }

  /// BootstrapInfo::resolve_bsm and resolve_args. The static arguments are resolved here
  /// always: that HotSpot can leave them to the JDK only saves time.
  fn bootstrap_arguments(&mut self, classname: &str, bootstrap_method: ju2, name: &str, descriptor: &str) -> Result<BootstrapArguments> {
    let (bsm_index, static_arguments) = {
      let method = vm!(self, class_loader).get(classname)?.get_bootstrap_method(bootstrap_method as usize);
      (method.get_method_ref(), method.get_arguments().clone())
    };
    // Resolving the next one runs Java code, which can move those before it.
    let caller = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), classname)?.get_ref();
    let caller = self.gc_root(caller);
    let bsm = self.resolve_bootstrap_argument(classname, bsm_index)?.as_ref();
    let bsm = self.gc_root(bsm);
    let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;
    let name = self.gc_root(name);
    let ty = if descriptor.starts_with('(') {
      self.create_method_type(classname, descriptor)?.as_ref()
    } else {
      self.type_mirror(classname, descriptor)?
    };
    let ty = self.gc_root(ty);
    let mut resolved = Vec::with_capacity(static_arguments.len());
    for index in static_arguments {
      let argument = self.resolve_bootstrap_argument(classname, index)?.as_ref();
      resolved.push(self.gc_root(argument));
    }
    // None: null. One that isn't null or an array: itself. Others: an Object[].
    let arguments = match resolved.len() {
      0 => 0,
      1 if resolved[0].get() != 0 && !vm!(self, heap).oop(resolved[0].get()).is_array() => resolved[0].get(),
      n => {
        let elements = resolved.iter().map(|r| types::Slot::obj_ref(r.get())).collect();
        vm!(self, heap).alloc_array("java/lang/Object", elements, n)?
      }
    };
    let all = [caller.get(), bsm.get(), name.get(), ty.get(), arguments].map(types::Slot::obj_ref);
    Ok(all)
  }

  /// Exceptions::wrap_dynamic_exception for what linking a constant or call site threw.
  fn linked<T>(&mut self, result: Result<T>) -> Result<T> {
    let thrown = match &result {
      Err(e) if e.downcast_ref::<errors::PendingException>().is_some() => Some(self.report_to_exception(e).0),
      Err(_) => None,
      Ok(_) => self.pending_exception.take(),
    };
    match thrown {
      Some(e) => Err(eyre!(errors::PendingException(self.wrap_dynamic_exception(e)))),
      None => result,
    }
  }

  /// Resolve the CONSTANT_Dynamic at `cp_index` of `classname` (JVMS §5.4.3.6),
  /// 1:1 with HotSpot ConstantPool::resolve_constant_at_impl(JVM_CONSTANT_Dynamic)
  /// and SystemDictionary::invoke_bootstrap_method. Returns the oop HotSpot keeps
  /// in resolved_references: the reference value, or the BOX for a primitive-
  /// typed constant (callers that push onto the operand stack unbox it — see
  /// `resolve_dynamic_constant_value`). A null result is cached as 0.
  pub(crate) fn resolve_dynamic_constant_oop(&mut self, classname: &str, cp_index: ju2) -> Result<ju4> {
    if let Some(&cached) = vm!(self, class_loader).get(classname)?
      .resolved_references.get(cp_index as usize).and_then(|c| c.get()) {
      return Ok(cached);
    }

    let (bootstrap_method, name, descriptor) =
      vm!(self, class_loader).get(classname)?.resolve_dynamic(cp_index)?;
    let value = self.bootstrap_arguments(classname, bootstrap_method, &name, &descriptor).and_then(|arguments| {
      self.call_and_resolve_method_unbox(
        "java/lang/invoke/MethodHandleNatives",
        "linkDynamicConstant",
        "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        &arguments,
      )
    });
    let value = self.linked(value)?.as_ref();

    // A primitive-typed constant must come back as exactly its box.
    if let Some(box_class) = primitive_box_class(&descriptor) {
      let fail = if value == 0 {
        Some("null result instead of box")
      } else if vm!(self, heap).get_obj_view(value)?.get_classname() != box_class {
        Some("primitive is not properly boxed")
      } else {
        None
      };
      if let Some(msg) = fail {
        // Not a LinkageError: thrown, but not recorded as the CP entry's result.
        let exc = self.alloc_exception_msg("java/lang/InternalError", msg).0;
        return Err(eyre!(errors::PendingException(exc)));
      }
    }

    // First resolver wins (HotSpot CASes resolved_references); every thread
    // then uses the winning value.
    let cf = vm!(self, class_loader).get(classname)?;
    cf.set_resolved_reference(cp_index as usize, value);
    Ok(*cf.resolved_references.get(cp_index as usize).and_then(|c| c.get()).unwrap_or(&value))
  }

  /// The operand-stack value of a CONSTANT_Dynamic (ldc / ldc_w / ldc2_w):
  /// references as-is, primitive constants unboxed from their box.
  pub(crate) fn resolve_dynamic_constant_value(&mut self, classname: &str, cp_index: ju2) -> Result<types::Slot> {
    let value = self.resolve_dynamic_constant_oop(classname, cp_index)?;
    let (_, _, descriptor) = vm!(self, class_loader).get(classname)?.resolve_dynamic(cp_index)?;
    if primitive_box_class(&descriptor).is_some() {
      return vm!(self, heap).get_obj_view(value)?.get_field("value");
    }
    Ok(types::Slot::obj_ref(value))
  }

  /// LinkResolver::resolve_invokedynamic: the adapter of a call site, and its appendix.
  fn link_call_site(&mut self, classname: &str, index: ju2) -> Result<ResolvedCallSite> {
    let (bootstrap_method, name, descriptor) = vm!(self, class_loader).get(classname)?.resolve_invokedynamic(index)?;
    let [caller, bsm, name, ty, arguments] = self.bootstrap_arguments(classname, bootstrap_method, &name, &descriptor)?;
    let appendix_box = vm!(self, heap).alloc_array("java/lang/Object", vec![types::Slot::NONE], 0)?;
    let appendix_box = self.gc_root(appendix_box);
    let member_name = self.call_and_resolve_method_unbox(
      "java/lang/invoke/MethodHandleNatives",
      "linkCallSite",
      "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/invoke/MemberName;",
      &[caller, bsm, name, ty, arguments, types::Slot::obj_ref(appendix_box.get())],
    )?.as_ref();
    if let Some(thrown) = self.pending_exception.take() { return Err(eyre!(errors::PendingException(thrown))); }
    if member_name == 0 { return Err(eyre!("linkCallSite returned null")); }
    let (method, appendix) = self.method_and_appendix(member_name, appendix_box.get())?;
    // SAFETY: a method stays as long as the VM.
    let code = CachedMethodCode::of(unsafe { &*method }).ok_or_else(|| eyre!("a call site adapter without code"))?;
    Ok(ResolvedCallSite { appendix, arg_slots: JavaThread::parse_argument_stack_slots(&descriptor), code })
  }

  /// SystemDictionary::unpack_method_and_appendix, with the holder initialized.
  pub(crate) fn method_and_appendix(&mut self, member_name: ju4, appendix_box: ju4) -> Result<(*const MethodInfo, ju4)> {
    let method = vm!(self, heap).get_obj_view(member_name)?.get_field("vmtarget")?.as_long() as *const MethodInfo;
    let appendix = vm!(self, heap).get_array_view(appendix_box)?.get(0)?.as_ref();
    // SAFETY: as above, and the holder outlives it.
    let holder = unsafe { method.as_ref().and_then(|m| m.holder().as_ref()) }.ok_or_else(|| eyre!("a linker MemberName without a method"))?;
    let [appendix] = self.init_class_with(holder.get_name(), [appendix])?;
    Ok((method, appendix))
  }

  /// What to remember of a LinkageError. Other exceptions are as if linking had not begun.
  fn linkage_error(&mut self, thrown: &color_eyre::eyre::Report) -> Result<Option<ResolutionError>> {
    let Some(thrown) = thrown.downcast_ref::<errors::PendingException>() else { return Ok(None) };
    let thrown = vm!(self, heap).get_obj_view(thrown.0)?;
    let class = thrown.get_classname().to_string();
    if !types::is_subtype(vm_mut!(self, class_loader), "java/lang/LinkageError", &class)? { return Ok(None); }
    let message = thrown.get_field("detailMessage")?.as_ref();
    let message = if message == 0 { None } else { Some(vm!(self, heap).get_string(message)?) };
    Ok(Some(ResolutionError { class, message }))
  }

  /// Interpreter: invokedynamic, with the program counter behind the instruction. The
  /// adapter is entered in place, with the appendix behind the arguments.
  pub(crate) fn exec_invokedynamic(&mut self) {
    if let Err(e) = self.try_invokedynamic() {
      self.pending_exception = Some(match e.downcast_ref::<errors::PendingException>() {
        Some(thrown) => thrown.0,
        None => self.report_to_exception(&e).0,
      });
    }
  }

  /// The call site of an invokedynamic in `class`, linked now if it isn't yet
  /// (LinkResolver::resolve_invokedynamic). `site` is the number in the instruction.
  pub(crate) fn call_site_link(&mut self, class: &'static ClassFile, site: usize) -> Result<&'static CallSiteLink> {
    let entry = class.resolved_indy.cell(site);
    if entry.get().is_none() {
      let site = self.link_call_site(class.get_name(), class.call_site_constant(site));
      match self.linked(site) {
        // Of several threads that link the site the first one wins.
        Ok(site) => {
          class.record_modified_oops();
          entry.set(CallSiteLink::Linked(site));
        }
        Err(e) => {
          let is_first = match self.linkage_error(&e)? {
            Some(error) => entry.set(CallSiteLink::Failed(error)),
            None => true,
          };
          if is_first { return Err(e); }
        }
      }
    }
    match entry.get().expect("linked") {
      link @ CallSiteLink::Linked(_) => Ok(link),
      CallSiteLink::Failed(error) => Err(eyre!(match &error.message {
        Some(message) => self.alloc_exception_msg(&error.class, message),
        None => self.alloc_exception(&error.class),
      })),
    }
  }

  fn try_invokedynamic(&mut self) -> Result<()> {
    let frame = self.get_current_frame_mut().unwrap();
    frame.read_ju2()?;
    let site = frame.read_ju2()? as usize;
    let class = frame.class_ptr;
    // SAFETY: classes stay as long as the VM.
    let class = unsafe { class.as_ref() }.ok_or_else(|| eyre!("invokedynamic in a method without a class"))?;
    let site = self.call_site_link(class, site)?.linked().expect("linked");
    self.enter_adapter(site.code.method_ptr, site.arg_slots, site.appendix)
  }
}

/// Box class of a primitive field descriptor (java_lang_boxing_object).
fn primitive_box_class(descriptor: &str) -> Option<&'static str> {
  Some(match descriptor {
    "Z" => "java/lang/Boolean",
    "B" => "java/lang/Byte",
    "C" => "java/lang/Character",
    "S" => "java/lang/Short",
    "I" => "java/lang/Integer",
    "J" => "java/lang/Long",
    "F" => "java/lang/Float",
    "D" => "java/lang/Double",
    _ => return None,
  })
}
