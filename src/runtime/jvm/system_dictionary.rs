//! Classes by the names that another class has for them (systemDictionary.cpp).

use std::ops::ControlFlow;

use super::*;
use super::link_resolver::{Call, FieldAccess, LinkInfo, GETSTATIC, INVOKEINTERFACE, INVOKESPECIAL, INVOKESTATIC, INVOKEVIRTUAL};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::class_loader::dictionary::{element_class, symbolic_name, Dictionary};
use crate::utils::{class_to_dotclass, get_argument_classnames, get_return_type_classname};

const NOT_FOUND: &str = "java/lang/ClassNotFoundException";
const NOT_FOUND_PREFIX: &str = "ClassNotFoundException: ";

/// ResolutionErrorTable: the class and message of an error and of its cause.
#[derive(Debug, Clone)]
pub(crate) struct ResolutionError {
    error: (String, Option<String>),
    cause: Option<(String, Option<String>)>,
}

impl JavaThread {
    /// ConstantPool::klass_at_impl for the class that the current instruction refers to, by itself or
    /// by a field or method. Break: the exception is pending.
    #[inline]
    pub(super) fn resolve_class_of_instruction(&mut self) -> ControlFlow<()> {
        let Some(frame) = self.frames.last() else { return ControlFlow::Continue(()) };
        // SAFETY: the pc is at the operands of an instruction, which has two bytes for an index.
        let [opcode, high, low] = unsafe { std::array::from_fn(|i| *frame.code_ptr.add(frame.pc + i - 1)) };
        let index = u16::from_be_bytes([high, low]);
        self.resolve_class_of_entry(index)?;
        // SAFETY: classes and methods stay as long as the VM.
        let (Some(holder), Some(method)) = (unsafe { (self.frames.last().and_then(|f| f.class_ptr.as_ref()), self.frames.last().and_then(|f| f.method_ptr().as_ref())) })
            else { return ControlFlow::Continue(()) };
        if !matches!(opcode, GETSTATIC..=INVOKEINTERFACE) || holder.constant_pool.is_member_linked(index, opcode) { return ControlFlow::Continue(()); }
        match self.link_member(holder, method, index, opcode) {
            Ok(()) => ControlFlow::Continue(()),
            Err(e) => {
                self.pending_exception = Some(self.report_to_exception(&e).0);
                ControlFlow::Break(())
            }
        }
    }

    /// The checks of LinkResolver for the field or method of an instruction, of which the class is resolved.
    #[cold]
    fn link_member(&mut self, holder: &'static ClassFile, method: &'static MethodInfo, index: u16, opcode: u8) -> Result<()> {
        match FieldAccess::of_opcode(opcode) {
            Some(access) => {
                let (class, name, descriptor) = holder.resolve_field_ref(index)?;
                let class = self.resolve_class_for(holder, &class)?;
                let link = LinkInfo { class: self.class_named(&class)?, name: &name, descriptor: &descriptor, current: Some(holder), tag: None };
                self.resolve_field(link, Some((access, method)))?;
            }
            None => {
                let call = match opcode {
                    INVOKEVIRTUAL => Call::Virtual,
                    INVOKESPECIAL => Call::Special,
                    INVOKESTATIC => Call::Static,
                    _ => Call::Interface,
                };
                self.link_method(holder, index, call)?;
            }
        }
        holder.constant_pool.set_member_linked(index, opcode);
        Ok(())
    }

    /// The method of a constant, or for invokespecial the one that it calls. None: a method that has to be
    /// linked in another way.
    pub(super) fn link_method(&mut self, holder: &'static ClassFile, index: u16, call: Call) -> Result<Option<&'static MethodInfo>> {
        let (class, name, descriptor) = holder.resolve_method_ref(index)?;
        let class = self.resolve_class_for(holder, &class)?;
        let link = LinkInfo { class: self.class_named(&class)?, name: &name, descriptor: &descriptor, current: Some(holder), tag: holder.constant_pool.method_tag_at(index) };
        if Self::is_signature_polymorphic(link) { return Ok(None); }
        let method = self.resolve_method(link, call)?;
        Ok(Some(if call == Call::Special { self.select_special_method(link, method)? } else { method }))
    }

    /// MethodHandles::is_signature_polymorphic_name
    fn is_signature_polymorphic(link: LinkInfo) -> bool {
        matches!(link.class.get_name(), "java/lang/invoke/MethodHandle" | "java/lang/invoke/VarHandle")
            && link.class.get_methods().iter().any(|method| method.has_polymorphic_signature() && method.get_name() == link.name)
    }

    /// The same for `ldc`, whose index has one byte.
    pub(super) fn resolve_class_of_ldc(&mut self) -> ControlFlow<()> {
        let Some(frame) = self.frames.last() else { return ControlFlow::Continue(()) };
        // SAFETY: as above.
        let index = unsafe { *frame.code_ptr.add(frame.pc) };
        self.resolve_class_of_entry(index as u16)
    }

    #[inline]
    fn resolve_class_of_entry(&mut self, index: u16) -> ControlFlow<()> {
        // SAFETY: classes stay as long as the VM.
        let Some(holder) = (unsafe { self.frames.last().and_then(|f| f.class_ptr.as_ref()) }) else { return ControlFlow::Continue(()) };
        if holder.constant_pool.is_class_resolved(index) { return ControlFlow::Continue(()); }
        match self.klass_at(holder, index) {
            Ok(()) => ControlFlow::Continue(()),
            Err(e) => {
                self.pending_exception = Some(self.report_to_exception(&e).0);
                ControlFlow::Break(())
            }
        }
    }

    /// ConstantPool::klass_at_impl: loads the class of an entry, or of the field or method there.
    #[cold]
    pub(crate) fn klass_at(&mut self, holder: &ClassFile, index: u16) -> Result<()> {
        if let Some(class_index) = holder.constant_pool.class_index_of(index) {
            if let Some(error) = self.saved_resolution_error(holder, class_index)? { return Err(error); }
            let name = holder.resolve_class_name(class_index)?;
            if let Err(e) = self.resolve_class_for(holder, &name).and_then(|found| self.check_klass_accessibility(holder, &found)) {
                let thrown = self.report_to_exception(&e).0;
                self.save_resolution_error(holder, class_index, thrown)?;
                return Err(errors::PendingException(thrown).into());
            }
        }
        holder.constant_pool.set_class_resolved(index);
        Ok(())
    }

    /// ConstantPool::throw_resolution_error: what the constant at `index` failed with before.
    pub(crate) fn saved_resolution_error(&mut self, holder: &ClassFile, index: u16) -> Result<Option<color_eyre::Report>> {
        let saved = vm!(self, class_loader).resolution_errors.get(&(&raw const *holder as usize, index)).map(|e| e.clone());
        saved.map(|saved| self.resolution_error(&saved)).transpose()
    }

    /// ConstantPool::save_and_throw_exception: exceptions that aren't LinkageErrors may not happen the next time.
    pub(crate) fn save_resolution_error(&mut self, holder: &ClassFile, index: u16, thrown: ju4) -> Result<()> {
        if !self.is_instance_of(thrown, "java/lang/LinkageError")? { return Ok(()); }
        let error = self.describe_error(thrown)?;
        // The first one stays.
        vm!(self, class_loader).resolution_errors.entry((&raw const *holder as usize, index)).or_insert(error);
        Ok(())
    }

    pub(crate) fn is_instance_of(&mut self, object: ju4, class: &str) -> Result<bool> {
        let kind = vm!(self, heap).get_obj_view(object)?.get_classname().to_owned();
        types::is_subtype(vm_mut!(self, class_loader), class, &kind)
    }

    fn describe_error(&mut self, thrown: ju4) -> Result<ResolutionError> {
        let heap = vm!(self, heap);
        let describe = |object: ju4| -> Result<(String, Option<String>)> {
            let view = heap.get_obj_view(object)?;
            let message = view.get(&types::THROWABLE_MESSAGE)?.as_ref();
            Ok((view.get_classname().to_owned(), if message == 0 { None } else { Some(heap.get_string(message)?) }))
        };
        let cause = heap.get_obj_view(thrown)?.get(&types::THROWABLE_CAUSE)?.as_ref();
        Ok(ResolutionError { error: describe(thrown)?, cause: if cause == 0 || cause == thrown { None } else { Some(describe(cause)?) } })
    }

    /// ConstantPool::throw_resolution_error
    fn resolution_error(&mut self, saved: &ResolutionError) -> Result<color_eyre::Report> {
        let cause = saved.cause.as_ref().map(|(class, message)| self.exception(class, message.as_deref()));
        self.error_with_cause(&saved.error.0, saved.error.1.as_deref(), cause)
    }

    fn exception(&mut self, class: &str, message: Option<&str>) -> ju4 {
        match message { Some(message) => self.alloc_exception_msg(class, message), None => self.alloc_exception(class) }.0
    }

    fn error_with_cause(&mut self, class: &str, message: Option<&str>, cause: Option<ju4>) -> Result<color_eyre::Report> {
        let _scope = self.scratch_scope();
        let cause = cause.map(|c| self.gc_root(c));
        let error = self.exception(class, message);
        if let Some(cause) = cause { vm!(self, heap).get_obj_view(error)?.put(&types::THROWABLE_CAUSE, types::Slot::obj_ref(cause.get()))?; }
        Ok(errors::PendingException(error).into())
    }

    /// SystemDictionary::resolve_or_fail, by the loader of `holder`: what the VM calls the class that
    /// `holder` calls `name`. It is loaded, with its supertypes.
    pub(crate) fn resolve_class_for(&mut self, holder: &ClassFile, name: &str) -> Result<String> {
        if !holder.is_of_java_loader() {
            return self.resolve_in_vm(name).or_else(|e| Err(self.handle_resolution_exception(name, e, true)?));
        }
        if let Some(known) = holder.known_class(name) { return Ok(known.into_owned()); }
        let mirror = self.mirror_of(holder)?;
        let loader = vm!(self, heap).get_obj_view(mirror)?.get_field("classLoader")?.as_ref();
        self.resolve_or_fail(loader, name)
    }

    /// The classes of the types in a descriptor, see `resolve_class_for`.
    pub(crate) fn resolve_types_for(&mut self, holder: &ClassFile, descriptor: &str) -> Result<()> {
        let types = if descriptor.starts_with('(') {
            let mut types = get_argument_classnames(descriptor);
            types.push(get_return_type_classname(descriptor));
            types
        } else {
            vec![crate::utils::descriptor_to_classname(descriptor)]
        };
        for ty in types.iter().filter(|t| !types::is_primitive(t)) { self.resolve_class_for(holder, ty)?; }
        Ok(())
    }

    fn resolve_or_fail(&mut self, loader: ju4, name: &str) -> Result<String> {
        self.resolve_or_null(loader, name)
            .and_then(|found| found.ok_or_else(|| eyre!("{NOT_FOUND_PREFIX}{name}")))
            .or_else(|e| Err(self.handle_resolution_exception(name, e, true)?))
    }

    /// The classes of the boot loader.
    fn resolve_in_vm(&mut self, name: &str) -> Result<String> {
        let loader = vm_mut!(self, class_loader);
        let Some(element) = element_class(name) else {
            loader.load_class(name)?;
            return Ok(name.to_owned());
        };
        let found = loader.load_boot(element)?;
        loader.build_supers(&found)?;
        if element.len() == name.len() { return Ok(found); }
        let array = name.replacen(element, &found, 1);
        loader.load_class(&array)?;
        Ok(array)
    }

    /// SystemDictionary::handle_resolution_exception: a class that isn't found is a
    /// NoClassDefFoundError. The boot loader (`is_boot`) throws nothing itself.
    fn handle_resolution_exception(&mut self, name: &str, error: color_eyre::Report, is_boot: bool) -> Result<color_eyre::Report> {
        const ERROR: &str = "java/lang/NoClassDefFoundError";
        // It can be a superclass that is missing.
        if let Some(missing) = error.to_string().strip_prefix(NOT_FOUND_PREFIX) {
            let cause = if is_boot { None } else { Some(self.exception(NOT_FOUND, Some(&class_to_dotclass(missing)))) };
            return self.error_with_cause(ERROR, Some(missing), cause);
        }
        let thrown = self.report_to_exception(&error).0;
        if !self.is_instance_of(thrown, NOT_FOUND)? { return Ok(errors::PendingException(thrown).into()); }
        self.error_with_cause(ERROR, Some(name), Some(thrown))
    }

    /// SystemDictionary::resolve_or_null, for a class or an array class. 0: the boot loader.
    pub(crate) fn resolve_or_null(&mut self, loader: ju4, name: &str) -> Result<Option<String>> {
        if loader == 0 { return self.resolve_in_vm(name).map(Some); }
        let Some(element) = element_class(name) else { return self.resolve_in_vm(name).map(Some) };
        let Some(found) = self.load_instance_class(loader, element)? else { return Ok(None) };
        let found = if element.len() == name.len() { found } else { name.replacen(element, &found, 1) };
        vm!(self, class_loader).load_class(&found)?;
        Ok(Some(found))
    }

    /// SystemDictionary::resolve_instance_class_or_null for a loader in Java.
    fn load_instance_class(&mut self, loader: ju4, name: &str) -> Result<Option<String>> {
        let dictionary = self.dictionary_of(loader)?;
        if let Some(known) = dictionary.find(name) { return Ok(Some(known)); }
        if self.loading_supers.iter().any(|(d, n)| std::ptr::eq(*d, dictionary) && n == name) {
            return Err(self.alloc_exception_msg("java/lang/ClassCircularityError", name).into());
        }
        if let Some(mirror) = self.find_loaded_class(loader, name)? {
            return Ok(Some(dictionary.add(name, vm!(self, heap).mirror_name(mirror)?)));
        }

        let _scope = self.scratch_scope();
        let loader = self.gc_root(loader);
        // ObjectLocker: a loader that isn't parallel capable loads one class at a time.
        let is_locked = vm!(self, heap).get_obj_view(loader.get())?.get(&types::LOADER_PARALLEL_LOCK_MAP)?.is_null();
        if is_locked {
            let monitor = self.inflate(loader.get());
            if !monitor.try_enter() { self.monitor_enter_blocked(&monitor, loader.get()); }
        }
        let found = match dictionary.find(name) {
            Some(known) => Ok(Some(known)),
            None => self.load_class_in_java(&loader, name, dictionary),
        };
        if is_locked {
            let is_owner = self.inflate(loader.get()).exit();
            debug_assert!(is_owner, "the lock taken above");
        }
        found
    }

    /// SystemDictionary::load_instance_class_impl
    fn load_class_in_java(&mut self, loader: &GcRoot, name: &str, dictionary: &Dictionary) -> Result<Option<String>> {
        let kind = vm!(self, heap).get_obj_view(loader.get())?.get_classname().to_owned();
        let java_name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &class_to_dotclass(name))?;
        let mirror = self.call_and_resolve_method(&kind, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;",
            &[types::Slot::obj_ref(loader.get()), types::Slot::obj_ref(java_name)])?;
        if let Some(thrown) = self.pending_exception.take() { return Err(errors::PendingException(thrown).into()); }
        if mirror.is_null() { return Ok(None); }
        let found = vm!(self, heap).mirror_name(mirror.as_ref())?;
        // A loader can return any class.
        if symbolic_name(found) != name { return Ok(None); }
        Ok(Some(dictionary.add(name, found)))
    }

    /// SystemDictionary::resolve_super_or_fail for the superclass and the interfaces of a class that
    /// `loader` defines.
    pub(crate) fn resolve_supers(&mut self, class: &mut ClassFile, loader: &GcRoot, dictionary: &'static Dictionary) -> Result<()> {
        self.loading_supers.push((dictionary, class.get_name().to_owned()));
        let resolved = self.resolve_super_names(class, loader);
        self.loading_supers.pop();
        let (superclass, interfaces) = resolved?;
        class.set_supers(superclass, interfaces);
        Ok(())
    }

    /// ClassFileParser::parse_interfaces, for one that the class file of `class` names.
    pub(crate) fn resolve_interface(&mut self, class: &str, interface: &str, loader: &GcRoot) -> Result<()> {
        let dictionary = self.dictionary_of(loader.get())?;
        self.loading_supers.push((dictionary, class.to_owned()));
        let resolved = self.resolve_or_fail(loader.get(), interface).and_then(|interface| self.check_is_interface(class, &interface));
        self.loading_supers.pop();
        resolved
    }

    fn resolve_super_names(&mut self, class: &ClassFile, loader: &GcRoot) -> Result<(String, Vec<String>)> {
        // `resolve_interface` has loaded them.
        let mut interfaces = vec![];
        for name in class.get_interfaces_arc().iter() {
            interfaces.push(self.resolve_or_fail(loader.get(), name)?);
        }
        let mut superclass = class.get_parent_name().to_owned();
        if class.has_parent() { superclass = self.resolve_or_fail(loader.get(), &superclass)?; }
        self.check_supers(class, loader, &superclass, &interfaces)?;
        Ok((superclass, interfaces))
    }
}
