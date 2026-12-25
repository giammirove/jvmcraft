//! What a call instruction calls (HotSpot's ciBytecodeStream::get_method and
//! LinkResolver, without loading anything).

use super::constant_pool::ConstantPool;
use super::signature::Signature;
use super::Unavailable::{self, Unresolved};
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::compiler::dependencies::Dependency;
use crate::compiler::runtime::dispatch::Selector;
use crate::runtime::jvm::link_resolver::MethodTag;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::FieldRef;

/// Methods and classes stay as long as the VM.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum CallTarget {
    Method(*const MethodInfo),
    /// Selected by the receiver's class.
    Selected(Selector),
    /// MethodHandle.invokeBasic: the method of the receiver's LambdaForm.
    InvokeBasic { form: FieldRef, vmentry: FieldRef, vmtarget: FieldRef },
    /// MethodHandle.linkToStatic and so on: the method of the MemberName, which is the last
    /// argument and isn't passed on.
    LinkTo { linker: Linker, vmtarget: FieldRef, vmindex: FieldRef },
    /// invokedynamic that wasn't linked yet: the adapter in the CallSiteLink whose address is the
    /// last argument, which isn't passed on.
    Adapter,
}

/// Virtual and Interface select a method for the receiver, by the index in the MemberName.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Linker { Static, Special, Virtual, Interface }

pub(crate) struct CallSite {
    pub(crate) target: CallTarget,
    pub(crate) has_receiver: bool,
    /// Of the arguments on the operand stack, with the receiver, and the result.
    pub(crate) signature: Signature,
    /// The last argument, if linking the site gave one: where the reference is, which the
    /// collector keeps up to date.
    pub(crate) appendix: Option<usize>,
    /// What the target is right for.
    pub(crate) dependency: Option<Dependency>,
    /// The interface that the receiver has to be of, for a call that doesn't select by it
    /// (`receiver_constraint` in Parse::do_call). The verifier doesn't check that.
    pub(crate) receiver_constraint: Option<*const ClassFile>,
}

pub(crate) use crate::runtime::jvm::link_resolver::{INVOKEINTERFACE, INVOKESPECIAL, INVOKESTATIC, INVOKEVIRTUAL};
pub(crate) const INVOKEDYNAMIC: u8 = 0xba;

impl<'a> ConstantPool<'a> {
    pub(crate) fn call_site(&self, op: u8, index: usize) -> Result<CallSite, Unavailable> {
        if op == INVOKEDYNAMIC { return self.dynamic_call_site(index); }
        let (class, name, desc) = self.holder.resolve_method_ref(index as u16).map_err(|_| Unresolved)?;
        let class = self.accessible_class(&class)?;
        let has_receiver = op != INVOKESTATIC;
        let signature = Signature::parse(&desc, has_receiver);
        let site = |target| Ok(CallSite { target, has_receiver, signature: signature.clone(), appendix: None, dependency: None, receiver_constraint: None });
        let direct = |m: &MethodInfo| site(CallTarget::Method(m));
        let selected = |(target, dependency)| Ok(CallSite { dependency, ..site(target)? });

        if matches!(class.get_name(), "java/lang/invoke/MethodHandle" | "java/lang/invoke/VarHandle")
            && class.get_methods().iter().any(|m| m.get_name() == name && m.has_polymorphic_signature()) {
            let member = |name| self.well_known_field("java/lang/invoke/MemberName", name);
            let link_to = |linker| site(CallTarget::LinkTo { linker, vmtarget: member("vmtarget")?, vmindex: member("vmindex")? });
            return match &*name {
                "invokeBasic" => site(CallTarget::InvokeBasic {
                    form: self.well_known_field("java/lang/invoke/MethodHandle", "form")?,
                    vmentry: self.well_known_field("java/lang/invoke/LambdaForm", "vmentry")?,
                    vmtarget: member("vmtarget")?,
                }),
                "linkToStatic" => link_to(Linker::Static),
                "linkToSpecial" => link_to(Linker::Special),
                "linkToVirtual" => link_to(Linker::Virtual),
                "linkToInterface" => link_to(Linker::Interface),
                "linkToNative" => site(CallTarget::Method(self.vm.link_to_native(class, &desc))),
                _ => self.method_handle_call_site(index, signature),
            };
        }
        if !self.holder.constant_pool.is_member_linked(index as u16, op) { self.check_method(op, index, class, &name, &desc)?; }
        match op {
            INVOKESTATIC => {
                let method = self.find_method(class, &name, &desc)?.filter(|m| m.is_static()).ok_or(Unresolved)?;
                // SAFETY: the holder outlives its method.
                if !self.vm.is_initialized(unsafe { &*method.holder() }) { return Err(Unresolved); }
                direct(method)
            }
            INVOKESPECIAL => {
                let mut method = self.find_method(class, &name, &desc)?.ok_or(Unresolved)?;
                // JVMS 6.5: super.method() is that of the direct superclass.
                let is_super_call = name != "<init>" && !class.is_interface() && !std::ptr::eq(class, self.holder)
                    && self.supertypes(self.holder)?.0.iter().any(|&c| std::ptr::eq(c, class));
                if is_super_call {
                    let parent = self.vm.loaded_class(self.holder.get_parent_name()).ok_or(Unresolved)?;
                    method = self.find_method(parent, &name, &desc)?.ok_or(Unresolved)?;
                }
                if method.is_static() || method.is_abstract() { return Err(Unresolved); }
                let receiver_constraint = (self.holder.is_interface() && name != "<init>").then_some(std::ptr::from_ref(self.holder));
                Ok(CallSite { receiver_constraint, ..direct(method)? })
            }
            INVOKEINTERFACE => {
                if !class.is_interface() { return Err(Unresolved); }
                let is_wanted = |m: &MethodInfo| m.get_name() == name && m.get_descriptor() == desc && !m.is_static();
                let (_, interfaces) = self.supertypes(class)?;
                for i in std::iter::once(class).chain(interfaces) {
                    let Some(index) = i.get_methods().iter().position(|m| is_wanted(m)) else { continue };
                    let method = &i.get_methods()[index];
                    return if method.is_private() { Ok(CallSite { receiver_constraint: Some(class), ..direct(method)? }) } else { site(CallTarget::Selected(Selector::Interface { interface: i, index })) };
                }
                let object = self.vm.loaded_class("java/lang/Object").ok_or(Unresolved)?;
                // HotSpot's inline cache asks LinkResolver about each new class of a receiver. Final methods are linked once.
                let is_final = self.find_method(object, &name, &desc)?.is_some_and(|m| m.is_final());
                let receiver_constraint = (!is_final).then_some(std::ptr::from_ref(class));
                Ok(CallSite { receiver_constraint, ..self.virtual_target(object, &name, &desc).and_then(selected)? })
            }
            _ => self.virtual_target(class, &name, &desc).and_then(selected),
        }
    }

    /// What LinkResolver checks of a method and its reference, but for what `call_site` does.
    fn check_method(&self, op: u8, index: usize, class: &ClassFile, name: &str, desc: &str) -> Result<(), Unavailable> {
        let is_interface = class.is_interface();
        let is_right_kind = match op {
            INVOKEVIRTUAL => !is_interface,
            INVOKEINTERFACE => is_interface,
            _ => true,
        };
        let tag = if is_interface { MethodTag::Interface } else { MethodTag::Class };
        if !is_right_kind || self.holder.constant_pool.method_tag_at(index as u16) != Some(tag) { return Err(Unresolved); }
        let method = self.find_method(class, name, desc)?.ok_or(Unresolved)?;
        // SAFETY: the holder outlives its method.
        let holder = unsafe { &*method.holder() };
        let is_direct = match op {
            INVOKESPECIAL if name == "<init>" => std::ptr::eq(holder, class),
            INVOKESPECIAL if is_interface => std::ptr::eq(class, self.holder) || self.holder.get_interfaces().iter().any(|i| *i == *class.get_name()),
            _ => true,
        };
        let is_clone_of_array = class.is_array_klass && name == "clone";
        if !is_direct || !is_clone_of_array && !self.will_link(op, index, class, holder, method.get_access_flags()) { return Err(Unresolved); }
        Ok(())
    }

    /// What a call of `method` through a MemberName calls, if it selects.
    pub(crate) fn selected_target(&self, method: &MethodInfo) -> Result<(CallTarget, Option<Dependency>), Unavailable> {
        // SAFETY: the holder outlives its method.
        let holder = unsafe { method.holder().as_ref() }.ok_or(Unresolved)?;
        if !holder.is_interface() { return self.virtual_target(holder, method.get_name(), method.get_descriptor()); }
        if method.is_private() { return Ok((CallTarget::Method(method), None)); }
        let index = holder.get_methods().iter().position(|m| std::ptr::eq(&**m, method)).ok_or(Unresolved)?;
        Ok((CallTarget::Selected(Selector::Interface { interface: holder, index }), None))
    }

    /// LinkResolver::linktime_resolve_virtual_method
    fn virtual_target(&self, class: &ClassFile, name: &str, desc: &str) -> Result<(CallTarget, Option<Dependency>), Unavailable> {
        const ACC_FINAL: u16 = 0x10;
        let (classes, _) = self.supertypes(class)?;
        let declared = classes.iter().flat_map(|c| c.get_methods()).find(|m| m.get_name() == name && m.get_descriptor() == desc);
        if let Some(m) = declared {
            if m.is_static() { return Err(Unresolved); }
            // Method::can_be_statically_bound
            let is_final = (m.get_access_flags() | class.get_access_flags()) & ACC_FINAL != 0 && !class.is_array_klass;
            if m.is_private() || (is_final && !m.is_abstract()) { return Ok((CallTarget::Method(&**m), None)); }
        }
        // Without a declaration it comes from an interface.
        if !class.vtable_built.load(std::sync::atomic::Ordering::Acquire) { return Err(Unresolved); }
        let index = class.vtable.iter().position(|e| e.get_name() == name && e.get_descriptor() == desc).ok_or(Unresolved)?;
        let selector = Selector::Virtual { class: classes[0], index };
        Ok(match Dependency::unique_concrete_method(classes[0], selector) {
            Some((method, dependency)) => (CallTarget::Method(method), Some(dependency)),
            None => (CallTarget::Selected(selector), None),
        })
    }

    /// The superclasses of a class, itself first, and all its superinterfaces.
    pub(super) fn supertypes(&self, class: &ClassFile) -> Result<(Vec<&'a ClassFile>, Vec<&'a ClassFile>), Unavailable> {
        let loaded = |name: &str| self.vm.loaded_class(name).ok_or(Unresolved);
        let mut classes = vec![loaded(class.get_name())?];
        while let Some(c) = classes.last().filter(|c| c.has_parent()) { classes.push(loaded(c.get_parent_name())?); }
        let mut interfaces: Vec<&ClassFile> = vec![];
        let mut names: Vec<_> = classes.iter().map(|c| c.get_interfaces_arc()).collect();
        while let Some(some) = names.pop() {
            for name in some.iter() {
                let i = loaded(name)?;
                if interfaces.iter().any(|&known| std::ptr::eq(known, i)) { continue; }
                interfaces.push(i);
                names.push(i.get_interfaces_arc());
            }
        }
        Ok((classes, interfaces))
    }

    /// JVMS 5.4.3.3
    fn find_method(&self, class: &ClassFile, name: &str, desc: &str) -> Result<Option<&'a MethodInfo>, Unavailable> {
        let (classes, interfaces) = self.supertypes(class)?;
        let find = |c: &&'a ClassFile| -> Option<&'a MethodInfo> {
            c.get_methods().iter().find(|m| m.get_name() == name && m.get_descriptor() == desc).map(|m| &**m)
        };
        if let Some(m) = classes.iter().find_map(find) { return Ok(Some(m)); }
        let inherited: Vec<_> = interfaces.iter().filter_map(find).filter(|m| !m.is_static() && !m.is_private()).collect();
        // The maximally-specific ones: no other interface that has the method extends theirs.
        let mut specific = vec![];
        for m in &inherited {
            let mut is_overridden = false;
            for other in &inherited {
                if std::ptr::eq(m.holder(), other.holder()) { continue; }
                // SAFETY: the holder outlives its method.
                let (_, extended) = self.supertypes(unsafe { &*other.holder() })?;
                is_overridden |= extended.iter().any(|&i| std::ptr::eq(i, m.holder()));
            }
            if !is_overridden { specific.push(*m); }
        }
        let mut concrete = specific.iter().filter(|m| !m.is_abstract());
        match (concrete.next(), concrete.next()) {
            (Some(_), Some(_)) => Err("call to a method of several interfaces".into()),
            (one, _) => Ok(one.or(specific.first()).copied()),
        }
    }

    pub(crate) fn well_known_field(&self, class: &str, name: &str) -> Result<FieldRef, Unavailable> {
        let layout = self.vm.loaded_class(class).ok_or(Unresolved)?.field_layout_if_built().ok_or(Unresolved)?;
        layout.find_field(class, name).ok_or(Unresolved)
    }

    /// A call of MethodHandle.invoke, invokeExact or a VarHandle accessor. A linked one calls its adapter, with the
    /// appendix behind the arguments (Interpreter: invokehandle).
    fn method_handle_call_site(&self, index: usize, signature: Signature) -> Result<CallSite, Unavailable> {
        let linked = self.holder.resolved_virtuals.get(index).and_then(|a| a.get()).ok_or(Unresolved)?;
        if linked.vtable_slot != JavaThread::INVOKEHANDLE_SLOT { return Err(Unresolved); }
        let appendix = self.holder.resolved_references.get(index).and_then(|r| r.get()).ok_or(Unresolved)?;
        Ok(CallSite {
            target: CallTarget::Method(linked.linked_method as *const MethodInfo),
            has_receiver: true,
            signature,
            appendix: (*appendix != 0).then_some(appendix as *const _ as usize),
            dependency: None,
            receiver_constraint: None,
        })
    }

    /// That of an invokedynamic without its appendix, linked or not.
    pub(crate) fn dynamic_signature(&self, site: usize) -> Option<Signature> {
        Some(Signature::parse(&self.holder.resolve_invokedynamic(self.holder.call_site_constant(site)).ok()?.2, false))
    }

    /// The same for invokedynamic.
    fn dynamic_call_site(&self, site: usize) -> Result<CallSite, Unavailable> {
        let linked = self.holder.resolved_indy.get(site).and_then(|a| a.get()?.linked()).ok_or(Unresolved)?;
        let (_, _, descriptor) = self.holder.resolve_invokedynamic(self.holder.call_site_constant(site)).map_err(|_| Unresolved)?;
        Ok(CallSite {
            target: CallTarget::Method(linked.code.method_ptr),
            has_receiver: false,
            signature: Signature::parse(&descriptor, false),
            appendix: (linked.appendix != 0).then_some(&raw const linked.appendix as usize),
            dependency: None,
            receiver_constraint: None,
        })
    }
}
