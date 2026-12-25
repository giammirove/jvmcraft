//! Which classes share a nest (JVMS 5.4.4; InstanceKlass::nest_host).

use std::sync::atomic::Ordering;

use color_eyre::eyre::Result;

use super::*;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::dictionary::symbolic_name;

impl JavaThread {
    /// The class named so in the VM's table.
    pub(crate) fn class_named(&self, name: &str) -> Result<&'static ClassFile> {
        // SAFETY: classes stay as long as the VM.
        Ok(unsafe { &*(vm!(self, class_loader).get(name)? as *const ClassFile) })
    }

    /// InstanceKlass::nest_host. A class whose host isn't there, or doesn't list it, is its own.
    pub(crate) fn nest_host(&mut self, class: &'static ClassFile) -> Result<&'static ClassFile> {
        // SAFETY: as above.
        if let Some(host) = unsafe { class.nest_host.load(Ordering::Acquire).as_ref() } { return Ok(host); }
        let mut host = class;
        if let Some(index) = class.get_nest_host().map(|host| host.get_host_class_index()) {
            match self.klass_at(class, index).and_then(|()| self.resolve_class_for(class, &class.resolve_class_name(index)?)) {
                Ok(name) if !name.starts_with('[') => {
                    let named = self.class_named(&name)?;
                    if named.is_in_package_of(class) && Self::has_nest_member(named, class) { host = named; }
                }
                Ok(_) => {}
                Err(e) => {
                    let thrown = self.report_to_exception(&e).0;
                    if self.is_instance_of(thrown, "java/lang/VirtualMachineError")? { return Err(errors::PendingException(thrown).into()); }
                }
            }
        }
        class.nest_host.store(std::ptr::from_ref(host).cast_mut(), Ordering::Release);
        Ok(host)
    }

    /// InstanceKlass::has_nest_member, by name
    fn has_nest_member(host: &ClassFile, class: &ClassFile) -> bool {
        host.get_nest_members().is_some_and(|members| members.get_classes().iter()
            .any(|&index| host.resolve_class_name(index).is_ok_and(|name| symbolic_name(&name) == symbolic_name(class.get_name()))))
    }

    /// Reflection.areNestMates (JVM_AreNestMates)
    pub(crate) fn are_nest_mates(&mut self, mirrors: [ju4; 2]) -> Result<bool> {
        let [a, b] = mirrors.map(|mirror| vm!(self, heap).mirror_name(mirror).map(str::to_owned));
        let (a, b) = (self.class_named(&a?)?, self.class_named(&b?)?);
        Ok(std::ptr::eq(self.nest_host(a)?, self.nest_host(b)?))
    }

    /// The host of the class that `mirror` is of, which isn't primitive or an array.
    pub(crate) fn nest_host_of(&mut self, mirror: ju4) -> Result<&'static ClassFile> {
        let name = vm!(self, heap).mirror_name(mirror)?.to_owned();
        let class = self.class_named(&name)?;
        self.nest_host(class)
    }

    /// JVM_GetNestMembers: the host, and those that it lists and that agree.
    pub(crate) fn nest_members(&mut self, mirror: ju4) -> Result<Vec<&'static ClassFile>> {
        let host = self.nest_host_of(mirror)?;
        let mut members = vec![host];
        for &index in host.get_nest_members().map_or(&[][..], |members| members.get_classes()) {
            match self.klass_at(host, index).and_then(|()| self.resolve_class_for(host, &host.resolve_class_name(index)?)) {
                Ok(name) if !name.starts_with('[') => {
                    let member = self.class_named(&name)?;
                    if std::ptr::eq(self.nest_host(member)?, host) { members.push(member); }
                }
                Ok(_) => {}
                Err(e) => {
                    let thrown = self.report_to_exception(&e).0;
                    if self.is_instance_of(thrown, "java/lang/VirtualMachineError")? { return Err(errors::PendingException(thrown).into()); }
                }
            }
        }
        Ok(members)
    }
}
