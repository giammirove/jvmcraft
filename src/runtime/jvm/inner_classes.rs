//! Classes in others (JVMS 4.7.6; InstanceKlass::compute_enclosing_class).

use color_eyre::eyre::Result;

use super::*;
use crate::class_loader::attributes::InnerClassesClass;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::dictionary::symbolic_name;

fn entries(class: &'static ClassFile) -> &'static [InnerClassesClass] { class.get_inner_classes().map_or(&[], |inner| inner.get_inner_classes()) }

impl JavaThread {
    /// The class of a mirror, None for a primitive type or an array.
    pub(crate) fn instance_class_of(&self, mirror: ju4) -> Result<Option<&'static ClassFile>> {
        let name = vm!(self, heap).mirror_name(mirror)?;
        if types::is_primitive(name) || name.starts_with('[') { return Ok(None); }
        self.class_named(name).map(Some)
    }

    /// Whether `holder` means `class` with a constant, given with its name. ConstantPool::klass_name_at_matches
    /// comes first: other classes aren't loaded. The name that a hidden class has for itself is in no loader.
    fn is_named(&mut self, holder: &'static ClassFile, (index, name): (u16, &str), class: &'static ClassFile) -> Result<bool> {
        if index != 0 && index == holder.this_class_index() { return Ok(std::ptr::eq(holder, class)); }
        Ok(name == symbolic_name(class.get_name()) && self.resolve_class_for(holder, name)? == class.get_name())
    }

    /// InstanceKlass::find_inner_classes_attr: what the class says of itself.
    pub(crate) fn inner_class_entry(&mut self, class: &'static ClassFile) -> Result<Option<&'static InnerClassesClass>> {
        for entry in entries(class) {
            if self.is_named(class, entry.inner_class(), class)? { return Ok(Some(entry)); }
        }
        Ok(None)
    }

    /// JVM_GetDeclaringClass: the class that this one is a member of.
    pub(crate) fn declaring_class(&mut self, class: &'static ClassFile) -> Result<Option<&'static ClassFile>> {
        let Some(entry) = self.inner_class_entry(class)? else { return Ok(None) };
        let (outer, is_member) = match (entry.get_outer_class_name(), class.get_enclosing_method()) {
            ("", None) => return Ok(None),
            ("", Some(method)) => (method.get_classname(), false),
            (outer, _) => (outer, true),
        };
        let outer = self.resolve_class_for(class, outer)?;
        if outer.starts_with('[') { return Err(self.inner_classes_disagree(&symbolic_name(&outer).replace('/', "."), class)); }
        let outer = self.class_named(&outer)?;
        self.check_for_inner_class(outer, class, is_member)?;
        Ok(is_member.then_some(outer))
    }

    /// JVM_GetDeclaredClasses
    pub(crate) fn declared_classes(&mut self, class: &'static ClassFile) -> Result<Vec<&'static ClassFile>> {
        let mut members = vec![];
        for entry in entries(class).iter().filter(|entry| !entry.get_inner_class_name().is_empty()) {
            if !self.is_named(class, entry.outer_class(), class)? { continue; }
            let member = self.resolve_class_for(class, entry.get_inner_class_name())?;
            let member = self.class_named(&member)?;
            self.check_for_inner_class(class, member, true)?;
            members.push(member);
        }
        Ok(members)
    }

    /// Reflection::check_for_inner_class: both have to know of each other.
    fn check_for_inner_class(&mut self, outer: &'static ClassFile, inner: &'static ClassFile, is_member: bool) -> Result<()> {
        for entry in entries(outer) {
            let is_of_outer = match entry.outer_class() {
                (_, "") => !is_member,
                constant => is_member && self.is_named(outer, constant, outer)?,
            };
            if is_of_outer && self.is_named(outer, entry.inner_class(), inner)? { return Ok(()); }
        }
        Err(self.inner_classes_disagree(&outer.external_name(), inner))
    }

    fn inner_classes_disagree(&mut self, outer: &str, inner: &ClassFile) -> color_eyre::Report {
        let inner = inner.external_name();
        self.alloc_exception_msg("java/lang/IncompatibleClassChangeError", &format!("{outer} and {inner} disagree on InnerClasses attribute")).into()
    }
}
