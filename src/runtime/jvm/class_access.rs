//! Which classes a class may name (reflection.cpp), and which it may extend (classFileParser.cpp).

use super::*;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::dictionary::{element_class, symbolic_name};
use crate::class_loader::methods::MethodInfo;
use crate::runtime::modules::ModuleEntry;
use crate::utils::class_to_dotclass;

const ILLEGAL_ACCESS: &str = "java/lang/IllegalAccessError";
const INCOMPATIBLE: &str = "java/lang/IncompatibleClassChangeError";
/// Verifier::NO_RELAX_ACCESS_CTRL_CHECK_VERSION
const NO_RELAXED_ACCESS_VERSION: u16 = 52;

/// Reflection::VerifyClassAccessResults
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Inaccessible { ModuleNotReadable, TypeNotExported, Other }

/// Reflection::verify_class_access, except for what older classes may do besides.
pub(crate) fn verify_class_access(current: &ClassFile, class: &ClassFile) -> Result<(), Inaccessible> {
    if std::ptr::eq(current, class) || current.is_in_package_of(class) { return Ok(()); }
    if !class.is_public() { return Err(Inaccessible::Other); }
    let (Some(from), Some(to)) = (current.module(), class.module()) else { return Ok(()) };
    if std::ptr::eq(from, to) || to.name.is_none() && from.can_read_all_unnamed() { return Ok(()); }
    if !from.can_read(to) { return Err(Inaccessible::ModuleNotReadable); }
    if to.is_open() || class.package_entry().is_some_and(|package| package.is_exported_to(from)) { return Ok(()); }
    Err(Inaccessible::TypeNotExported)
}

impl JavaThread {
    /// LinkResolver::check_klass_accessibility, by the VM's name of a class or array class.
    pub(crate) fn check_klass_accessibility(&mut self, holder: &ClassFile, name: &str) -> Result<()> {
        let Some(class) = element_class(name).and_then(|name| vm!(self, class_loader).find_loaded_class(name)) else { return Ok(()) };
        let Err(reason) = verify_class_access(holder, class) else { return Ok(()) };
        if reason == Inaccessible::Other && self.can_relax_access_check(holder, class)? { return Ok(()); }
        let loaders = [self.loader_of(holder)?, self.loader_of(class)?];
        let message = match self.module_message([holder, class], loaders, reason)? {
            Some(message) => message,
            None => format!("failed to access class {} from class {} ({})", class.external_name(), holder.external_name(),
                self.places_of([class, holder], [loaders[1], loaders[0]])?),
        };
        Err(self.alloc_exception_msg(ILLEGAL_ACCESS, &message).into())
    }

    /// can_relax_access_check_for: classes for older versions from the same place, on the class path.
    pub(super) fn can_relax_access_check(&mut self, holder: &ClassFile, class: &ClassFile) -> Result<bool> {
        if [holder, class].iter().any(|c| c.get_major_version() >= NO_RELAXED_ACCESS_VERSION) { return Ok(false); }
        let [holder, class] = [self.mirror_of(holder)?, self.mirror_of(class)?].map(|mirror| vm!(self, heap).get_obj_view(mirror));
        let (holder, class) = (holder?, class?);
        let loader = holder.get_field("classLoader")?.as_ref();
        let is_same = |field| -> Result<bool> { Ok(holder.get_field(field)?.as_ref() == class.get_field(field)?.as_ref()) };
        Ok(is_same("classLoader")? && is_same("protectionDomain")? && self.is_trusted_loader(loader)?)
    }

    /// java_lang_ClassLoader::is_trusted_loader: the system's loader or one of its parents.
    fn is_trusted_loader(&mut self, loader: ju4) -> Result<bool> {
        let _scope = self.scratch_scope();
        let loader = self.gc_root(loader);
        let mut trusted = self.call_and_resolve_method("java/lang/ClassLoader", "getSystemClassLoader", "()Ljava/lang/ClassLoader;", &[])?.as_ref();
        while trusted != loader.get() {
            if trusted == 0 { return Ok(false); }
            trusted = vm!(self, heap).get_obj_view(trusted)?.get(&types::LOADER_PARENT)?.as_ref();
        }
        Ok(true)
    }

    pub(super) fn loader_of(&mut self, class: &ClassFile) -> Result<ju4> {
        let mirror = self.mirror_of(class)?;
        Ok(vm!(self, heap).get_obj_view(mirror)?.get_field("classLoader")?.as_ref())
    }

    /// Reflection::verify_class_access_msg. None: the modules aren't the reason.
    fn module_message(&self, [holder, class]: [&ClassFile; 2], loaders: [ju4; 2], reason: Inaccessible) -> Result<Option<String>> {
        let (Some(from), Some(to)) = (holder.module(), class.module()) else { return Ok(None) };
        let unnamed = |loader| -> Result<String> {
            let heap = vm!(self, heap);
            let module = if loader == 0 { heap.boot_unnamed_module() } else { heap.get_obj_view(loader)?.get(&types::LOADER_UNNAMED_MODULE)?.as_ref() };
            Ok(format!("unnamed module @{:#x}", heap.obj_hash(module)))
        };
        let named = |module: &ModuleEntry| module.name.as_ref().map(|name| format!("module {name}"));
        let from_name = match named(from) { Some(name) => name, None => unnamed(loaders[0])? };
        let to_name = match named(to) { Some(name) => name, None => unnamed(loaders[1])? };
        let because = match reason {
            Inaccessible::Other => return Ok(None),
            Inaccessible::ModuleNotReadable => format!("{from_name} does not read {to_name}"),
            Inaccessible::TypeNotExported => format!("{to_name} does not export {} to {from_name}", class_to_dotclass(class.package().unwrap_or_default())),
        };
        Ok(Some(format!("class {} (in {from_name}) cannot access class {} (in {to_name}) because {because}", holder.external_name(), class.external_name())))
    }

    /// Klass::joint_in_module_of_loader if both are in the same module, or else class_in_module_of_loader of each.
    pub(crate) fn places_of(&self, classes: [&ClassFile; 2], loaders: [ju4; 2]) -> Result<String> {
        let [first, second] = classes;
        let same_module = match (self.module_of(first), self.module_of(second)) { (Some(a), Some(b)) => std::ptr::eq(a, b), _ => false };
        Ok(if same_module {
            format!("{} and {}", first.external_name(), self.class_in_module_of_loader(second, loaders[1], "are", false)?)
        } else {
            format!("{}; {}", self.class_in_module_of_loader(first, loaders[0], "is", false)?, self.class_in_module_of_loader(second, loaders[1], "is", false)?)
        })
    }

    /// Klass::module, also of an array class: that of its elements, or java.base.
    fn module_of(&self, class: &ClassFile) -> Option<&'static ModuleEntry> {
        if !class.get_name().starts_with('[') { return class.module(); }
        let loader = vm!(self, class_loader);
        match element_class(class.get_name()) {
            None => Some(loader.java_base),
            Some(element) => loader.find_loaded_class(element)?.module(),
        }
    }

    /// Klass::class_in_module_of_loader. `verb`: "is", or "are" after the name of another class.
    pub(crate) fn class_in_module_of_loader(&self, class: &ClassFile, loader: ju4, verb: &str, with_parent: bool) -> Result<String> {
        let module = match self.module_of(class).and_then(|module| Some((module, module.name.as_ref()?))) {
            None => "unnamed module".to_owned(),
            Some((module, name)) => {
                let java_base = vm!(self, class_loader).java_base;
                match module.version().filter(|_| module.shows_version(class.is_privileged(), java_base)) {
                    Some(version) => format!("module {name}@{version}"),
                    None => format!("module {name}"),
                }
            }
        };
        // is_builtin_class_loader_data
        let is_builtin = loader == 0 || vm!(self, heap).get_obj_view(loader)?.get_classname().starts_with("jdk/internal/loader/ClassLoaders$");
        let parent = if is_builtin || !with_parent { String::new() } else {
            let parent = vm!(self, heap).get_obj_view(loader)?.get(&types::LOADER_PARENT)?;
            format!(", parent loader {}", self.loader_name_and_id(parent)?)
        };
        Ok(format!("{} {verb} in {module} of loader {}{parent}", class.external_name(), self.loader_name_and_id(types::Slot::obj_ref(loader))?))
    }

    /// What ClassFileParser::parse_interfaces checks of each interface.
    pub(super) fn check_is_interface(&mut self, class: &ClassFile, interface: &str) -> Result<()> {
        let Some(interface) = vm!(self, class_loader).find_loaded_class(interface) else { return Ok(()) };
        if interface.is_interface() { return Ok(()); }
        let loader = self.loader_of(interface)?;
        let message = format!("class {} can not implement {}, because it is not an interface ({})",
            class.external_name(), interface.external_name(), self.class_in_module_of_loader(interface, loader, "is", false)?);
        Err(self.alloc_exception_msg(INCOMPATIBLE, &message).into())
    }

    /// ClassFileParser::post_process_parsed_stream and fill_instance_klass: what a class that `loader`
    /// defines may extend and override.
    pub(super) fn check_supers(&mut self, class: &ClassFile, loader: &GcRoot, superclass: &str, interfaces: &[String]) -> Result<()> {
        let name = class.external_name();
        let find = |jt: &Self, name: &str| vm!(jt, class_loader).find_loaded_class(name).map(|class| &raw const *class);
        // SAFETY: classes aren't unloaded.
        let superclass = find(self, superclass).filter(|_| class.has_parent()).map(|class| unsafe { &*class });
        let refuse = |jt: &mut Self, message: String| -> Result<()> { Err(jt.alloc_exception_msg(INCOMPATIBLE, &message).into()) };
        if let Some(superclass) = superclass {
            let super_name = superclass.external_name();
            if superclass.is_interface() { return refuse(self, format!("class {name} has interface {super_name} as super class")); }
            if superclass.is_final() { return refuse(self, format!("class {name} cannot inherit from final class {super_name}")); }
            if let Some(message) = self.why_not_permitted(superclass, class, loader)? { return refuse(self, message); }
            self.check_super_access(class, loader, superclass, if superclass.is_abstract_class() { "abstract superclass" } else { "superclass" }, "superclass access check")?;
        }
        for interface in interfaces.iter().rev() {
            // SAFETY: as above.
            let Some(interface) = find(self, interface).map(|class| unsafe { &*class }) else { continue };
            if let Some(message) = self.why_not_permitted(interface, class, loader)? { return refuse(self, message); }
            self.check_super_access(class, loader, interface, "superinterface", "superinterface check")?;
        }
        if let Some((holder, method)) = self.overridden_final_method(class, superclass) {
            return refuse(self, format!("class {name} overrides final method {}.{}{}", holder.external_name(), method.get_name(), method.get_descriptor()));
        }
        // check_illegal_static_method
        if class.is_interface() && class.get_major_version() < NO_RELAXED_ACCESS_VERSION {
            if let Some(method) = class.get_methods().iter().find(|m| m.is_static() && m.get_name() != "<clinit>") {
                let message = format!("Illegal static method {} in interface {name}", method.get_name());
                return Err(self.alloc_exception_msg("java/lang/VerifyError", &message).into());
            }
        }
        Ok(())
    }

    /// InstanceKlass::has_as_permitted_subclass, for `class`, which `loader` defines. None: it is.
    fn why_not_permitted(&mut self, sealed: &ClassFile, class: &ClassFile, loader: &GcRoot) -> Result<Option<String>> {
        let Some(permitted) = sealed.permitted_subclasses() else { return Ok(None) };
        let (name, sealed_name) = (class.external_name(), sealed.external_name());
        let sealed_loader = self.loader_of(sealed)?;
        let [loader, sealed_loader] = [loader.get(), sealed_loader].map(|loader| self.loader_name_and_id(types::Slot::obj_ref(loader)));
        let (loader, sealed_loader) = (loader?, sealed_loader?);
        if let (Some(module), Some(sealed_module)) = (class.module(), sealed.module()) {
            if !std::ptr::eq(module, sealed_module) {
                let [module, sealed_module] = [module, sealed_module].map(|m| m.name.as_deref().unwrap_or("unnamed module"));
                return Ok(Some(format!("Failed same module check: subclass {name} is in module '{module}' with loader {loader}, \
                    and sealed class {sealed_name} is in module '{sealed_module}' with loader {sealed_loader}")));
            }
        }
        if !class.is_public() && !class.is_in_package_of(sealed) {
            let [package, sealed_package] = [class, sealed].map(|c| c.package().unwrap_or("unnamed").to_owned());
            return Ok(Some(format!("Failed same package check: non-public subclass {name} is in package '{package}' with classloader {loader}, \
                and sealed class {sealed_name} is in package '{sealed_package}' with classloader {sealed_loader}")));
        }
        if permitted.iter().any(|permitted| **permitted == *symbolic_name(class.get_name())) { return Ok(None); }
        Ok(Some(format!("Failed listed permitted subclass check: class {name} is not a permitted subclass of {sealed_name}")))
    }

    /// check_super_class_access and check_super_interface_access, for the access
    fn check_super_access(&mut self, class: &ClassFile, loader: &GcRoot, other: &ClassFile, what: &str, check: &str) -> Result<()> {
        let Err(reason) = verify_class_access(class, other) else { return Ok(()) };
        let other_loader = self.loader_of(other)?;
        let loaders = [loader.get(), other_loader];
        let message = match self.module_message([class, other], loaders, reason)? {
            Some(message) => format!("{check} failed: {message}"),
            None => format!("class {} cannot access its {what} {} ({})", class.external_name(), other.external_name(), self.places_of([class, other], loaders)?),
        };
        Err(self.alloc_exception_msg(ILLEGAL_ACCESS, &message).into())
    }

    /// check_final_method_override: a method of a superclass that `class` may not override but does.
    fn overridden_final_method(&self, class: &ClassFile, superclass: Option<&'static ClassFile>) -> Option<(&'static ClassFile, &'static MethodInfo)> {
        let loader = vm!(self, class_loader);
        let mut current = superclass;
        while let Some(holder) = current {
            for method in holder.get_methods().iter().filter(|m| m.is_final() && !m.is_static() && !m.is_private()) {
                let is_overridden = class.get_methods().iter()
                    .any(|m| !m.is_static() && !m.is_private() && m.get_name() == method.get_name() && m.get_name() != "<init>" && m.get_descriptor() == method.get_descriptor());
                if is_overridden && (method.is_public() || method.is_protected() || class.is_in_package_of(holder)) { return Some((holder, method)); }
            }
            // SAFETY: classes aren't unloaded.
            current = holder.has_parent().then(|| loader.find_loaded_class(holder.get_parent_name())).flatten().map(|class| &raw const *class).map(|class| unsafe { &*class });
        }
        None
    }
}
