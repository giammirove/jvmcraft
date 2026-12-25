//! LinkResolver: finds the field or method of a symbolic reference, and checks whether the class
//! with the reference may use it (JVMS 5.4.3.2 to 5.4.4).

use color_eyre::eyre::Result;

use super::*;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::fields::FieldInfo;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::jni::{external_method_name, external_type_name};

const ABSTRACT_METHOD: &str = "java/lang/AbstractMethodError";
const ILLEGAL_ACCESS: &str = "java/lang/IllegalAccessError";
const INCOMPATIBLE_CHANGE: &str = "java/lang/IncompatibleClassChangeError";
const NO_SUCH_FIELD: &str = "java/lang/NoSuchFieldError";
const NO_SUCH_METHOD: &str = "java/lang/NoSuchMethodError";

pub(crate) const GETSTATIC: u8 = 0xb2;
pub(crate) const PUTSTATIC: u8 = 0xb3;
pub(crate) const GETFIELD: u8 = 0xb4;
pub(crate) const PUTFIELD: u8 = 0xb5;
pub(crate) const INVOKEVIRTUAL: u8 = 0xb6;
pub(crate) const INVOKESPECIAL: u8 = 0xb7;
pub(crate) const INVOKESTATIC: u8 = 0xb8;
pub(crate) const INVOKEINTERFACE: u8 = 0xb9;

const ACC_PUBLIC: u16 = 0x1;
const ACC_PRIVATE: u16 = 0x2;
const ACC_PROTECTED: u16 = 0x4;
const ACC_STATIC: u16 = 0x8;

/// Final fields may only be set by the initializers, of classes since this version.
const STRICT_FINAL_VERSION: u16 = 53;

/// The four instructions for calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call { Static, Special, Virtual, Interface }

/// What a constant says that a method is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MethodTag { Class, Interface }

/// The four instructions for fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FieldAccess { pub(crate) is_static: bool, pub(crate) is_put: bool }

impl FieldAccess {
    pub(crate) const GET_STATIC: Self = FieldAccess { is_static: true, is_put: false };
    pub(crate) const PUT_STATIC: Self = FieldAccess { is_static: true, is_put: true };
    pub(crate) const GET_FIELD: Self = FieldAccess { is_static: false, is_put: false };
    pub(crate) const PUT_FIELD: Self = FieldAccess { is_static: false, is_put: true };

    pub(crate) fn of_opcode(opcode: u8) -> Option<Self> {
        match opcode {
            GETSTATIC => Some(Self::GET_STATIC),
            PUTSTATIC => Some(Self::PUT_STATIC),
            GETFIELD => Some(Self::GET_FIELD),
            PUTFIELD => Some(Self::PUT_FIELD),
            _ => None,
        }
    }
    #[cfg(jit)]
    pub(crate) fn opcode(self) -> u8 {
        match (self.is_static, self.is_put) {
            (true, false) => GETSTATIC,
            (true, true) => PUTSTATIC,
            (false, false) => GETFIELD,
            (false, true) => PUTFIELD,
        }
    }
    /// Whether `method`, of the class with the field, may set the field if it is final.
    pub(crate) fn may_set_final(self, holder: &ClassFile, method: &MethodInfo) -> bool {
        holder.get_major_version() < STRICT_FINAL_VERSION || method.get_name() == self.initializer()
    }
    fn initializer(self) -> &'static str { if self.is_static { "<clinit>" } else { "<init>" } }
}

/// LinkInfo: a symbolic reference of which the class is resolved.
#[derive(Clone, Copy)]
pub(crate) struct LinkInfo<'a> {
    pub(crate) class: &'static ClassFile,
    pub(crate) name: &'a str,
    pub(crate) descriptor: &'a str,
    /// The class that has the reference. Without it, everything is accessible.
    pub(crate) current: Option<&'static ClassFile>,
    /// None if the reference isn't a constant.
    pub(crate) tag: Option<MethodTag>,
}

impl LinkInfo<'_> {
    fn external_name(&self) -> String { external_method_name(&self.class.external_name(), self.name, self.descriptor) }
    fn is_of_array(&self) -> bool { self.class.get_name().starts_with('[') }
}

fn holder_of(method: &MethodInfo) -> &'static ClassFile {
    // SAFETY: each method has a holder, and classes stay as long as the VM.
    unsafe { &*method.holder() }
}

/// Method::external_name
fn external_name_of(method: &MethodInfo) -> String { external_method_name(&holder_of(method).external_name(), method.get_name(), method.get_descriptor()) }

/// Its result, name and parameters, as in Java source.
fn signature_of(method: &MethodInfo) -> String {
    let name = external_name_of(method);
    let (result, parameters) = (name.split(' ').next().unwrap_or_default(), &name[name.find('(').unwrap_or(0)..]);
    format!("{result} {}{parameters}", method.get_name())
}

/// The words of modifiers that messages have.
fn modifiers_of(method: &MethodInfo) -> &'static str {
    match (method.is_abstract(), method.is_private()) {
        (true, _) => "abstract ",
        (false, true) => "private ",
        (false, false) => "",
    }
}

impl JavaThread {
    fn link_error<T>(&mut self, class: &str, message: String) -> Result<T> { Err(self.alloc_exception_msg(class, &message).into()) }

    /// linktime_resolve_static_method, linktime_resolve_special_method and so on.
    pub(crate) fn resolve_method(&mut self, link: LinkInfo, call: Call) -> Result<&'static MethodInfo> {
        let is_interface = match call {
            Call::Virtual => false,
            Call::Interface => true,
            Call::Static | Call::Special => link.class.is_interface(),
        };
        let method = if is_interface { self.resolve_interface_method(link, call)? } else { self.resolve_class_method(link, call)? };
        match call {
            Call::Interface => {}
            Call::Static => if !method.is_static() {
                return self.link_error(INCOMPATIBLE_CHANGE, format!("Expected static method '{}'", external_name_of(method)));
            },
            Call::Special => self.check_special(link, method)?,
            Call::Virtual => {
                if link.class.is_interface() && method.is_private() {
                    let caller = link.current.map_or("<null>", |class| class.get_name());
                    return self.link_error(INCOMPATIBLE_CHANGE, format!(
                        "private interface method requires invokespecial, not invokevirtual: method '{}', caller-class: {caller}", external_name_of(method)));
                }
            }
        }
        if matches!(call, Call::Special | Call::Virtual) && method.is_static() {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Expecting non-static method '{}'", external_name_of(method)));
        }
        Ok(method)
    }

    /// What is only for invokespecial.
    fn check_special(&mut self, link: LinkInfo, method: &MethodInfo) -> Result<()> {
        if method.get_name() == "<init>" && !std::ptr::eq(holder_of(method), link.class) {
            return self.link_error(NO_SUCH_METHOD, format!("{}: method '{}' not found", link.class.external_name(), signature_of(method)));
        }
        let Some(current) = link.current.filter(|_| link.class.is_interface()) else { return Ok(()) };
        // is_same_or_direct_interface
        if std::ptr::eq(current, link.class) || vm!(self, class_loader).has_direct_interface(current, link.class) { return Ok(()); }
        self.link_error(INCOMPATIBLE_CHANGE, format!(
            "Interface method reference: '{}', is not in a direct superinterface of {}", external_name_of(method), current.external_name()))
    }

    /// LinkResolver::resolve_method, for a reference to a method of a class
    fn resolve_class_method(&mut self, link: LinkInfo, call: Call) -> Result<&'static MethodInfo> {
        if call == Call::Virtual && link.class.is_interface() {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Found interface {}, but class was expected", link.class.external_name()));
        }
        if link.tag == Some(MethodTag::Interface) {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Method '{}' must be Methodref constant", link.external_name()));
        }
        // Those of MethodHandle and VarHandle have to be linked in another way.
        let found = vm!(self, class_loader).look_up_method(link.class, link.name, link.descriptor)?.filter(|method| !method.has_polymorphic_signature());
        self.check_method(link, found)
    }

    /// LinkResolver::resolve_interface_method
    fn resolve_interface_method(&mut self, link: LinkInfo, call: Call) -> Result<&'static MethodInfo> {
        if !link.class.is_interface() {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Found class {}, but interface was expected", link.class.external_name()));
        }
        if link.tag == Some(MethodTag::Class) {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Method '{}' must be InterfaceMethodref constant", link.external_name()));
        }
        let found = vm!(self, class_loader).look_up_method(link.class, link.name, link.descriptor)?;
        let method = self.check_method(link, found)?;
        if call != Call::Static && method.is_static() {
            return self.link_error(INCOMPATIBLE_CHANGE, format!("Expected instance not static method '{}'", link.external_name()));
        }
        Ok(method)
    }

    fn check_method(&mut self, link: LinkInfo, found: Option<&'static MethodInfo>) -> Result<&'static MethodInfo> {
        let Some(method) = found else { return self.link_error(NO_SUCH_METHOD, format!("'{}'", link.external_name())) };
        if let Some(current) = link.current { self.check_method_accessibility(current, link, method)?; }
        Ok(method)
    }

    fn check_method_accessibility(&mut self, current: &'static ClassFile, link: LinkInfo, method: &MethodInfo) -> Result<()> {
        let holder = holder_of(method);
        // Arrays have a public clone (JVMS 2.15).
        if link.is_of_array() && method.get_name() == "clone" && holder.get_name() == "java/lang/Object" { return Ok(()); }
        if self.verify_member_access(current, link.class, holder, method.get_access_flags())? { return Ok(()); }
        let kinds: String = [(method.is_abstract(), "abstract "), (method.is_protected(), "protected "), (method.is_private(), "private ")]
            .into_iter().filter_map(|(is_so, name)| is_so.then_some(name)).collect();
        let message = format!("class {} tried to access {kinds}method '{}' ({})", current.external_name(), external_name_of(method), self.places_of_classes(current, holder)?);
        self.link_error(ILLEGAL_ACCESS, message)
    }

    fn places_of_classes(&mut self, first: &ClassFile, second: &ClassFile) -> Result<String> {
        let loaders = [self.loader_of(first)?, self.loader_of(second)?];
        self.places_of([first, second], loaders)
    }

    /// Reflection::verify_member_access: whether `current` may use a member of `holder` with these
    /// flags, by way of the class `resolved`.
    pub(crate) fn verify_member_access(&mut self, current: &'static ClassFile, resolved: &'static ClassFile, holder: &'static ClassFile, flags: u16) -> Result<bool> {
        if std::ptr::eq(current, holder) || flags & ACC_PUBLIC != 0 { return Ok(true); }
        if flags & ACC_PROTECTED != 0 && !current.is_interface() && self.klass_is_subtype_of(current, holder)?
            && (flags & ACC_STATIC != 0 || std::ptr::eq(holder, resolved) || self.klass_is_subtype_of(current, resolved)? || self.klass_is_subtype_of(resolved, current)?) {
            return Ok(true);
        }
        if flags & ACC_PRIVATE == 0 { if current.is_in_package_of(holder) { return Ok(true); } }
        else if std::ptr::eq(self.nest_host(current)?, self.nest_host(holder)?) { return Ok(true); }
        self.can_relax_access_check(current, holder)
    }

    /// runtime_resolve_special_method: the method that invokespecial calls.
    pub(crate) fn select_special_method(&mut self, link: LinkInfo, method: &'static MethodInfo) -> Result<&'static MethodInfo> {
        let mut selected = method;
        if let Some(current) = link.current.filter(|_| method.get_name() != "<init>") {
            // is_subclass_of, which an interface isn't for its superinterfaces
            let calls_super = !std::ptr::eq(current, link.class) && !link.class.is_interface() && self.klass_is_subtype_of(current, link.class)?;
            if calls_super {
                let found = vm!(self, class_loader).superclass(current)?.map(|superclass| vm!(self, class_loader).look_up_instance_method(superclass, method.get_name(), method.get_descriptor(), true));
                let found = found.transpose()?.flatten();
                let Some(found) = found else { return self.link_error(ABSTRACT_METHOD, format!("'{}'", external_name_of(method))) };
                selected = found;
            }
        }
        if selected.is_abstract() {
            let name = external_method_name(&link.class.external_name(), selected.get_name(), selected.get_descriptor());
            return self.link_error(ABSTRACT_METHOD, format!("'{name}'"));
        }
        Ok(selected)
    }

    /// runtime_resolve_interface_method: the method that invokeinterface calls for a receiver, which implements the interface.
    pub(crate) fn select_interface_method(&mut self, resolved: &'static MethodInfo, receiver: &ClassFile) -> Result<&'static MethodInfo> {
        if resolved.is_private() { return Ok(resolved); }
        let selected = vm!(self, class_loader).look_up_instance_method(receiver, resolved.get_name(), resolved.get_descriptor(), false)?;
        match selected {
            Some(selected) if !selected.is_public() => {
                let name = external_method_name(&receiver.external_name(), selected.get_name(), selected.get_descriptor());
                self.link_error(ILLEGAL_ACCESS, format!("'{name}'"))
            }
            Some(selected) if !selected.is_abstract() => Ok(selected),
            _ => Err(self.abstract_method_error(resolved, selected, Some(receiver))),
        }
    }

    /// LinkResolver::throw_abstract_method_error
    pub(crate) fn abstract_method_error(&mut self, resolved: &MethodInfo, selected: Option<&MethodInfo>, receiver: Option<&ClassFile>) -> color_eyre::Report {
        let holder = holder_of(resolved);
        let missing = match receiver {
            Some(receiver) => format!("Receiver class {} does not define or inherit an implementation of the", receiver.external_name()),
            None => "Missing implementation of".to_owned(),
        };
        // Klass::external_kind
        let kind = if holder.is_interface() { "interface" } else if holder.is_abstract_class() { "abstract class" } else { "class" };
        let selected = selected.filter(|selected| !std::ptr::eq(*selected, resolved))
            .map_or_else(String::new, |selected| format!(" Selected method is '{}{}'.", modifiers_of(selected), external_name_of(selected)));
        let message = format!("{missing} resolved method '{}{}' of {kind} {}.{selected}", modifiers_of(resolved), signature_of(resolved), holder.external_name());
        self.alloc_exception_msg(ABSTRACT_METHOD, &message).into()
    }

    /// LinkResolver::resolve_field: the field and the class that has it. `access` is None if the
    /// reference isn't used by an instruction, and `method` the one with the instruction.
    pub(crate) fn resolve_field(&mut self, link: LinkInfo, access: Option<(FieldAccess, &MethodInfo)>) -> Result<(&'static ClassFile, &'static FieldInfo)> {
        let Some((holder, field)) = vm!(self, class_loader).look_up_field(link.class, link.name, link.descriptor)? else {
            return self.link_error(NO_SUCH_FIELD, format!(
                "Class {} does not have member field '{} {}'", link.class.external_name(), external_type_name(link.descriptor), link.name));
        };
        if let (Some(current), Some((access, method))) = (link.current, access) {
            self.check_field_accessibility(current, link.class, holder, field)?;
            let kind = if access.is_static { "static" } else { "non-static" };
            let name = format!("{}.{}", link.class.external_name(), link.name);
            if access.is_static != field.is_static() { return self.link_error(INCOMPATIBLE_CHANGE, format!("Expected {kind} field {name}")); }
            if access.is_put && field.is_final() {
                if !std::ptr::eq(holder, current) {
                    return self.link_error(ILLEGAL_ACCESS, format!(
                        "Update to {kind} final field {name} attempted from a different class ({}) than the field's declaring class", current.external_name()));
                }
                if !access.may_set_final(holder, method) {
                    let initializer = access.initializer();
                    return self.link_error(ILLEGAL_ACCESS, format!(
                        "Update to {kind} final field {name} attempted from a different method ({}) than the initializer method {initializer} ", method.get_name()));
                }
            }
        }
        Ok((holder, field))
    }

    fn check_field_accessibility(&mut self, current: &'static ClassFile, resolved: &'static ClassFile, holder: &'static ClassFile, field: &FieldInfo) -> Result<()> {
        let flags = field.get_access_flags();
        if self.verify_member_access(current, resolved, holder, flags)? { return Ok(()); }
        let kind = if flags & ACC_PROTECTED != 0 { "protected " } else if flags & ACC_PRIVATE != 0 { "private " } else { "" };
        let message = format!("class {} tried to access {kind}field {}.{} ({})", current.external_name(), holder.external_name(), field.get_name(), self.places_of_classes(current, holder)?);
        self.link_error(ILLEGAL_ACCESS, message)
    }
}
