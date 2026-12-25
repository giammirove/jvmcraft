//! Constants of the class whose method is compiled (ciStreams, ciField, and
//! ciEnv::get_klass_by_index and get_constant_by_index).
//!
//! An entry that the interpreter hasn't resolved is looked up among the loaded
//! classes.

use crate::class_loader::dictionary::element_class;
use crate::runtime::jvm::class_access::verify_class_access;
use super::Unavailable::{self, Unresolved};
use super::Ci;
use super::objects::FieldValue;
use crate::class_loader::class_file::{ClassFile, FieldEntry, ResolvedFieldEntry, ResolvedStaticEntry, TosState, ADDED_FIELDS};
use crate::utils::ju4;

/// trust_final_non_static_fields. Those of Class: see `is_set_later`.
fn trusts_final_fields(holder: &ClassFile) -> bool {
    let name = holder.get_name();
    if name == "java/lang/System" { return false; }
    let package = name.rsplit_once('/').map_or("", |(package, _)| package);
    matches!(package, "java/lang/invoke" | "sun/invoke" | "java/lang/reflect" | "jdk/internal/reflect" | "jdk/internal/foreign/layout"
        | "jdk/internal/foreign" | "jdk/internal/vm/vector" | "jdk/incubator/vector" | "java/lang")
        || holder.is_hidden_class
        || holder.get_parent_name() == "java/lang/Record"
        || matches!(name, "java/util/concurrent/atomic/AtomicIntegerFieldUpdater$AtomicIntegerFieldUpdaterImpl"
            | "java/util/concurrent/atomic/AtomicLongFieldUpdater$CASUpdater" | "java/util/concurrent/atomic/AtomicLongFieldUpdater$LockedUpdater"
            | "java/util/concurrent/atomic/AtomicReferenceFieldUpdater$AtomicReferenceFieldUpdaterImpl")
}

/// Here a mirror gets its final fields after others can see it: once, but for the loader.
fn is_set_later(entry: &FieldEntry, value: &FieldValue) -> bool {
    &*entry.declaring_class == "java/lang/Class" && (&*entry.name == "classLoader" || value.is_default())
}

fn dimensions(descriptor: &str) -> usize { descriptor.bytes().take_while(|&b| b == b'[').count() }

impl Ci {
    /// ciField::constant_value_of: of a field that never changes once its object is there, or once it
    /// has a value. The number: so many dimensions of an array there are stable, too.
    pub(crate) fn constant_field(&self, holder: &ClassFile, entry: &FieldEntry, object: usize) -> Option<(FieldValue, usize)> {
        let field = holder.get_fields().iter().find(|f| !f.is_static() && f.get_name() == &*entry.name && f.get_descriptor() == &*entry.descriptor)?;
        let is_stable = field.has_stable_annotation() && holder.is_privileged();
        if !(is_stable || field.is_final() && trusts_final_fields(holder)) { return None; }
        let value = self.field_value(object, entry)?;
        if is_stable && value.is_default() || is_set_later(entry, &value) { return None; }
        Some((value, if is_stable { dimensions(&entry.descriptor) } else { 0 }))
    }
}

pub(crate) struct ConstantPool<'a> {
    pub(crate) vm: &'a Ci,
    pub(crate) holder: &'a ClassFile,
}

impl<'a> ConstantPool<'a> {
    /// A class to test against or to make arrays of.
    pub(crate) fn klass(&self, index: usize) -> Result<&'a ClassFile, Unavailable> {
        // SAFETY: classes stay as long as the VM.
        if let Some(k) = self.holder.resolved_klass(index) { return Ok(unsafe { &*k }); }
        let name = self.holder.resolve_class_name(index as u16).map_err(|_| Unresolved)?;
        self.accessible_class(&name)
    }

    /// ciEnv::get_klass_by_index: one that the holder may not access is as if it weren't loaded.
    pub(crate) fn accessible_class(&self, name: &str) -> Result<&'a ClassFile, Unavailable> {
        self.class_by_name(name).filter(|class| self.is_accessible(class)).ok_or(Unresolved)
    }

    /// ciEnv::check_klass_accessibility: of an array that of its elements counts, and primitive types always are.
    fn is_accessible(&self, class: &ClassFile) -> bool {
        element_class(class.get_name()).and_then(|name| self.vm.loaded_class(name)).is_none_or(|element| verify_class_access(self.holder, element).is_ok())
    }

    /// ciEnv::get_klass_by_name: the loaded class that the holder calls so. None also if its loader
    /// hasn't been asked for it.
    pub(crate) fn class_by_name(&self, name: &str) -> Option<&'a ClassFile> {
        let class = self.vm.loaded_class(&self.holder.known_class(name)?)?;
        // The VM hasn't read that of a built-in loader yet if another one's has the name.
        (self.holder.is_of_java_loader() || !class.is_of_java_loader()).then_some(class)
    }

    /// The array class with elements of `element`.
    pub(crate) fn array_of(&self, element: &ClassFile) -> Result<&'a ClassFile, Unavailable> {
        let known = element.array_klass.load(std::sync::atomic::Ordering::Acquire);
        // SAFETY: as in `klass`.
        if !known.is_null() { return Ok(unsafe { &*known }); }
        let name = element.get_name();
        let name = if element.is_array_klass { format!("[{name}") } else { format!("[L{name};") };
        self.vm.loaded_class(&name).ok_or(Unresolved)
    }

    pub(crate) fn field(&self, index: usize) -> Result<ResolvedFieldEntry, Unavailable> {
        if let Some(e) = self.holder.resolved_fields.get(index).and_then(|c| c.get()) { return Ok(e); }
        let e = self.field_entry(index)?;
        Ok(ResolvedFieldEntry { field: e.field, tos_state: TosState::from_descriptor(&e.descriptor), is_volatile: e.is_volatile })
    }
    pub(crate) fn field_entry(&self, index: usize) -> Result<&'a FieldEntry, Unavailable> {
        let (class, name, desc) = self.holder.resolve_field_ref(index as u16).map_err(|_| Unresolved)?;
        let layout = self.accessible_class(&class)?.field_layout_if_built().ok_or(Unresolved)?;
        // Of fields with the same name that of the most derived class comes last.
        layout.entries.iter().rev().find(|e| *e.name == *name && *e.descriptor == *desc).ok_or(Unresolved)
    }

    /// The value of a field that is constant in this object, see `Ci::constant_field`.
    pub(crate) fn constant_field(&self, index: usize, object: usize) -> Option<(FieldValue, usize)> {
        let entry = self.field_entry(index).ok()?;
        self.vm.constant_field(self.vm.loaded_class(&entry.declaring_class)?, entry, object)
    }

    /// ciField::is_call_site_target
    pub(crate) fn is_call_site_target(&self, index: usize) -> bool {
        self.field_entry(index).is_ok_and(|e| &*e.declaring_class == "java/lang/invoke/CallSite" && &*e.name == "target")
    }

    /// The same as `constant_field` for a static field.
    pub(crate) fn is_constant_static(&self, index: usize, holder: &ClassFile) -> bool {
        let Ok((_, name, desc)) = self.holder.resolve_field_ref(index as u16) else { return false };
        // System.in, out and err: setIn and so on change them.
        holder.get_name() != "java/lang/System" && self.vm.is_initialized(holder)
            && holder.get_fields().iter().any(|f| f.is_static() && f.is_final() && f.get_name() == name && f.get_descriptor() == desc)
    }
    /// How many dimensions of the array in a constant static field are stable.
    pub(crate) fn stable_dimensions(&self, index: usize, holder: &ClassFile) -> usize {
        let Ok((_, name, desc)) = self.holder.resolve_field_ref(index as u16) else { return 0 };
        if !desc.starts_with('[') || !holder.is_privileged() { return 0; }
        let is_stable = holder.get_fields().iter().any(|f| f.is_static() && f.get_name() == name && f.get_descriptor() == desc && f.has_stable_annotation());
        if is_stable { dimensions(&desc) } else { 0 }
    }

    pub(crate) fn static_field(&self, index: usize) -> Result<ResolvedStaticEntry, Unavailable> {
        if let Some(e) = self.holder.resolved_statics.get(index).and_then(|c| c.get()) { return Ok(*e); }
        let (class, name, desc) = self.holder.resolve_field_ref(index as u16).map_err(|_| Unresolved)?;
        let _fields_stay = ADDED_FIELDS.read();
        let (holder, is_volatile) = self.find_static_field(&class, &name, &desc)?;
        if !self.vm.is_initialized(holder) { return Err(Unresolved); }
        let index = holder.static_field_index(&name).ok_or(Unresolved)?;
        Ok(ResolvedStaticEntry { holder, index: index as u16, tos_state: TosState::from_descriptor(&desc), is_volatile })
    }

    /// JVMS 5.4.3.2: in the class, its interfaces, its superclass.
    fn find_static_field(&self, class: &str, name: &str, desc: &str) -> Result<(&'a ClassFile, bool), Unavailable> {
        let class = self.accessible_class(class)?;
        self.search_static_field(class.get_name(), name, desc)?.ok_or(Unresolved)
    }
    fn search_static_field(&self, class: &str, name: &str, desc: &str) -> Result<Option<(&'a ClassFile, bool)>, Unavailable> {
        let class = self.vm.loaded_class(class).ok_or(Unresolved)?;
        if let Some(f) = class.get_fields().iter().find(|f| f.get_name() == name && f.get_descriptor() == desc) {
            return if f.is_static() { Ok(Some((class, f.is_volatile()))) } else { Err(Unresolved) };
        }
        let interfaces = class.get_interfaces_arc();
        let parent = class.has_parent().then(|| class.get_parent_name());
        for c in interfaces.iter().map(|i| i.as_str()).chain(parent) {
            if let Some(found) = self.search_static_field(c, name, desc)? { return Ok(Some(found)); }
        }
        Ok(None)
    }

    /// Where the reference of a constant is: a string and the like, if it is
    /// resolved. The collector keeps it up to date.
    pub(crate) fn resolved_reference(&self, index: usize) -> Result<*const ju4, Unavailable> {
        self.holder.ldc_resolved_reference(index).ok_or(Unresolved)?;
        Ok(self.holder.resolved_references.get(index).and_then(|c| c.get()).ok_or(Unresolved)?)
    }
}
