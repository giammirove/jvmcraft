//! java.lang.Module and jdk.internal.loader.BootLoader (Module.c, modules.cpp).

use color_eyre::eyre::Result;

use crate::class_loader::dictionary::Dictionary;
use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::*;
use crate::runtime::modules::{Duplicate, ModuleEntry, JAVA_BASE};
use crate::runtime::types::{self, Slot};
use crate::utils::ju4;

const ILLEGAL_ARGUMENT: &str = "java/lang/IllegalArgumentException";

impl JavaThread {
  fn string_or_none(&self, string: ju4) -> Result<Option<String>> {
    if string == 0 { Ok(None) } else { vm!(self, heap).get_string(string).map(Some) }
  }

  fn error<T>(&mut self, class: &str, message: &str) -> Result<T> { Err(self.alloc_exception_msg(class, message).into()) }

  /// Modules::define_module
  pub(crate) fn exec_native_define_module0(&mut self, args: &NativeArgs) -> Result<Slot> {
    let [module, is_open, version, location, packages] = [0, 1, 2, 3, 4].map(|i| args.params[i].as_ref());
    if module == 0 { return self.error("java/lang/NullPointerException", "Null module object"); }
    let fields = vm!(self, heap).get_obj_view(module)?;
    let (name, loader) = (fields.get_field("name")?.as_ref(), fields.get_field("loader")?.as_ref());
    let Some(name) = self.string_or_none(name)? else { return self.error("java/lang/NullPointerException", "Null module name") };
    let (version, location) = (self.string_or_none(version)?, self.string_or_none(location)?);
    let dictionary = self.dictionary_of(loader)?;

    let mut names = vec![];
    if packages != 0 {
      let elements: Vec<ju4> = vm!(self, heap).get_array_view(packages)?.refs().iter().map(|e| e.as_ref()).collect();
      for element in elements {
        let Some(package) = self.string_or_none(element)? else { return self.error(ILLEGAL_ARGUMENT, "Bad package name") };
        let package = package.replace('.', "/");
        // Modules::verify_package_name
        if package.is_empty() || package.starts_with('/') || package.ends_with('/') || package.contains("//") || package.contains([';', '[']) {
          return self.error(ILLEGAL_ARGUMENT, &format!("Invalid package name: {package} for module: {name}"));
        }
        if !dictionary.is_boot && !dictionary.is_platform && (package == "java" || package.starts_with("java/")) {
          let loader = self.loader_name_and_id(Slot::obj_ref(loader))?;
          return self.error(ILLEGAL_ARGUMENT, &format!("Class loader (instance of): {loader} tried to define prohibited package name: {}", package.replace('/', ".")));
        }
        names.push(package);
      }
    }

    if name == JAVA_BASE {
      let java_base = vm!(self, class_loader).java_base;
      if java_base.module() != 0 { return self.error("java/lang/InternalError", "Module java.base is already defined"); }
      dictionary.modules.add_packages(java_base, names);
      java_base.define(module, version, location, is_open != 0);
      self.set_module_entry(module, java_base)?;
      return self.patch_java_base_entries(module);
    }
    match dictionary.modules.add(&name, names) {
      Ok(entry) => {
        entry.define(module, version, location, is_open != 0);
        self.set_module_entry(module, entry)?;
        Ok(Slot::NONE)
      }
      Err(Duplicate::Module) => self.error("java/lang/IllegalStateException", &format!("Module {name} is already defined")),
      // throw_dup_pkg_exception
      Err(Duplicate::Package { name: package, of }) => {
        let owner = of.name.as_ref().map_or("the unnamed module".to_owned(), |of| format!("another module, {of},"));
        self.error("java/lang/IllegalStateException", &format!("Package {package} for module {name} is already in {owner} defined to the class loader"))
      }
    }
  }

  fn set_module_entry(&mut self, module: ju4, entry: &'static ModuleEntry) -> Result<()> {
    vm!(self, heap).get_obj_view(module)?.put_field("module_entry", Slot::long(entry as *const ModuleEntry as usize as i64))
  }

  /// ModuleEntryTable::patch_javabase_entries: the classes that were loaded before.
  fn patch_java_base_entries(&mut self, module: ju4) -> Result<Slot> {
    for name in vm!(self, heap).get_class_names_iter() {
      let Some(mirror) = vm!(self, heap).get_class_ref(&name) else { continue };
      let mirror = vm!(self, heap).get_obj_view(mirror)?;
      if mirror.get_field("module")?.is_null() { mirror.put_field("module", Slot::obj_ref(module))?; }
    }
    Ok(Slot::NONE)
  }

  /// get_module_entry
  fn module_entry(&mut self, module: ju4) -> Result<&'static ModuleEntry> {
    let fields = vm!(self, heap).get_obj_view(module)?;
    // SAFETY: only `set_module_entry` sets it, and entries stay.
    if let Some(entry) = unsafe { (fields.get_field("module_entry")?.as_long() as usize as *const ModuleEntry).as_ref() } { return Ok(entry); }
    if fields.get_field("name")?.is_null() { return Ok(self.dictionary_of(fields.get_field("loader")?.as_ref())?.modules.unnamed); }
    self.error(ILLEGAL_ARGUMENT, "module is invalid")
  }

  /// Modules::add_reads_module
  pub(crate) fn exec_native_add_reads0(&mut self, args: &NativeArgs) -> Result<Slot> {
    let [from, to] = [0, 1].map(|i| args.params[i].as_ref());
    if from == 0 { return self.error("java/lang/NullPointerException", "from_module is null"); }
    let from = self.module_entry(from)?;
    let to = if to == 0 { None } else { Some(self.module_entry(to)?) };
    if from.name.is_some() && !to.is_some_and(|to| std::ptr::eq(from, to)) { from.add_read(to); }
    Ok(Slot::NONE)
  }

  /// The package and its module; None: all packages of the module are exported.
  fn exported_package(&mut self, args: &NativeArgs, module: &str) -> Result<Option<(&'static crate::runtime::modules::PackageEntry, &'static ModuleEntry)>> {
    let [from, package] = [0, 1].map(|i| args.params[i].as_ref());
    if package == 0 { return self.error("java/lang/NullPointerException", "package is null"); }
    if from == 0 { return self.error("java/lang/NullPointerException", &format!("{module} is null")); }
    let entry = self.module_entry(from)?;
    if entry.is_open() { return Ok(None); }
    let loader = vm!(self, heap).get_obj_view(from)?.get_field("loader")?.as_ref();
    let package = vm!(self, heap).get_string(package)?.replace('.', "/");
    match self.dictionary_of(loader)?.modules.package(&package) {
      Some(package) => Ok(Some((package, entry))),
      None => self.error(ILLEGAL_ARGUMENT, &format!("Package {package} not found in {module} {}", entry.name.as_deref().unwrap_or_default())),
    }
  }

  /// Modules::add_module_exports, also for addExportsToAll0, which has no third parameter.
  pub(crate) fn exec_native_add_exports0(&mut self, args: &NativeArgs) -> Result<Slot> {
    let Some((package, from)) = self.exported_package(args, "from_module")? else { return Ok(Slot::NONE) };
    let to = match args.params.get(2) { Some(to) if !to.is_null() => Some(self.module_entry(to.as_ref())?), _ => None };
    if !to.is_some_and(|to| std::ptr::eq(from, to)) { package.export_to(to); }
    Ok(Slot::NONE)
  }

  /// Modules::add_module_exports_to_all_unnamed
  pub(crate) fn exec_native_add_exports_to_all_unnamed0(&mut self, args: &NativeArgs) -> Result<Slot> {
    if let Some((package, _)) = self.exported_package(args, "module")? { package.export_to_all_unnamed(); }
    Ok(Slot::NONE)
  }

  /// ClassLoader::get_system_package
  pub(crate) fn exec_native_get_system_package_location(&mut self, args: &NativeArgs) -> Result<Slot> {
    let package = vm!(self, heap).get_string(args.params[0].as_ref())?;
    match vm!(self, class_loader).boot_package_location(&package) {
      Some(location) => Ok(Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &location)?)),
      None => Ok(Slot::NULL),
    }
  }

  /// ClassLoader::get_system_packages
  pub(crate) fn system_package_names(&mut self) -> Result<Slot> {
    let boot = vm!(self, class_loader).boot;
    self.string_array(&boot.modules.packages_with_classes())
  }

  /// JVM_GetVmArguments and others
  pub(crate) fn string_array(&mut self, strings: &[String]) -> Result<Slot> {
    let strings: Vec<Slot> = strings.iter()
      .map(|string| vm!(self, heap).alloc_string(vm_mut!(self, class_loader), string).map(Slot::obj_ref)).collect::<Result<_>>()?;
    let count = strings.len();
    Ok(Slot::obj_ref(vm!(self, heap).alloc_array("java/lang/String", strings, count)?))
  }

  /// ClassLoaderData::class_loader_data: with the modules and classes of a loader. 0: the boot loader.
  pub(crate) fn dictionary_of(&mut self, loader: ju4) -> Result<&'static Dictionary> {
    if loader == 0 { return Ok(vm!(self, class_loader).boot); }
    let mut dictionaries = vm!(self, class_loader).dictionaries.lock();
    let loader = vm!(self, heap).get_obj_view(loader)?;
    let known = loader.get_field("loader_data")?.as_long() as usize as *const Dictionary;
    // SAFETY: only set below, and never freed.
    if let Some(known) = unsafe { known.as_ref() } { return Ok(known); }
    let is_platform = loader.get_classname() == "jdk/internal/loader/ClassLoaders$PlatformClassLoader";
    let dictionary = Dictionary::new(false, is_platform);
    dictionaries.push(dictionary);
    loader.put_field("loader_data", types::Slot::long(dictionary as *const Dictionary as usize as i64))?;
    Ok(dictionary)
  }
}
