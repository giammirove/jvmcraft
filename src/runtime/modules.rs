//! The modules and packages that the VM knows (moduleEntry.cpp, packageEntry.cpp). Each class loader
//! has its own, in its `Dictionary`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::RwLock;

use crate::class_loader::dictionary::Dictionary;
use crate::utils::ju4;

/// ModuleEntry. It stays as long as the VM, so that its address is what identifies it.
#[derive(Debug, Default)]
pub(crate) struct ModuleEntry {
  /// The java.lang.Module, which the collector updates. 0: java.base before it is defined, or an unnamed
  /// module, which the class loader has.
  module: AtomicU64,
  /// None: the unnamed module of a loader.
  pub(crate) name: Option<String>,
  description: RwLock<Description>,
  reads: RwLock<Reads>,
}

#[derive(Debug, Default, Clone)]
struct Description {
  version: Option<String>,
  location: Option<String>,
  is_open: bool,
}

#[derive(Debug, Default)]
struct Reads {
  all_unnamed: bool,
  modules: Vec<&'static ModuleEntry>,
}

pub(crate) const JAVA_BASE: &str = "java.base";

impl ModuleEntry {
  fn new(name: Option<&str>) -> &'static ModuleEntry {
    Box::leak(Box::new(ModuleEntry { name: name.map(str::to_owned), ..Default::default() }))
  }

  pub(crate) fn module(&self) -> ju4 { self.module.load(Ordering::Acquire) }
  pub(crate) fn version(&self) -> Option<String> { self.description.read().version.clone() }
  pub(crate) fn location(&self) -> Option<String> { self.description.read().location.clone() }
  /// All packages of an unnamed module are open.
  pub(crate) fn is_open(&self) -> bool { self.name.is_none() || self.description.read().is_open }

  pub(crate) fn define(&self, module: ju4, version: Option<String>, location: Option<String>, is_open: bool) {
    *self.description.write() = Description { version, location, is_open };
    self.module.store(module, Ordering::Release);
  }

  /// ModuleEntry::add_read. None: all unnamed modules.
  pub(crate) fn add_read(&self, other: Option<&'static ModuleEntry>) {
    let mut reads = self.reads.write();
    match other {
      None => reads.all_unnamed = true,
      Some(other) => if !reads.modules.iter().any(|m| std::ptr::eq(*m, other)) { reads.modules.push(other) },
    }
  }

  /// ModuleEntry::should_show_version, in messages. `is_builtin`: it is of the boot or platform loader.
  pub(crate) fn shows_version(&self, is_builtin: bool, java_base: &ModuleEntry) -> bool {
    let is_in = |prefix: &str| self.location().is_some_and(|location| location.starts_with(prefix));
    !(is_builtin && is_in("jrt:/java.") || is_builtin && is_in("jrt:/jdk.") && self.version() == java_base.version())
  }

  pub(crate) fn can_read_all_unnamed(&self) -> bool { self.name.is_none() || self.reads.read().all_unnamed }

  /// ModuleEntry::can_read
  pub(crate) fn can_read(&self, other: &ModuleEntry) -> bool {
    // Unnamed modules read all modules, and all of them read java.base.
    if self.name.is_none() || other.name.as_deref() == Some(JAVA_BASE) { return true; }
    self.reads.read().modules.iter().any(|m| std::ptr::eq(*m, other))
  }
}

/// PackageEntry
#[derive(Debug)]
pub(crate) struct PackageEntry {
  pub(crate) module: &'static ModuleEntry,
  exports: RwLock<Exports>,
  /// A class of it was loaded.
  pub(crate) has_classes: AtomicBool,
}

#[derive(Debug, Default)]
struct Exports {
  to_all: bool,
  to_all_unnamed: bool,
  to: Vec<&'static ModuleEntry>,
}

impl PackageEntry {
  /// PackageEntry::set_exported. None: to all modules.
  pub(crate) fn export_to(&self, module: Option<&'static ModuleEntry>) {
    let mut exports = self.exports.write();
    match module {
      None => exports.to_all = true,
      Some(module) => if !exports.to.iter().any(|m| std::ptr::eq(*m, module)) { exports.to.push(module) },
    }
  }

  pub(crate) fn export_to_all_unnamed(&self) { self.exports.write().to_all_unnamed = true; }

  /// PackageEntry::is_unqual_exported and is_qexported_to
  pub(crate) fn is_exported_to(&self, module: &ModuleEntry) -> bool {
    let exports = self.exports.read();
    exports.to_all || exports.to_all_unnamed && module.name.is_none() || exports.to.iter().any(|m| std::ptr::eq(*m, module))
  }
}

/// ModuleEntryTable and PackageEntryTable of a class loader.
#[derive(Debug)]
pub(crate) struct Modules {
  pub(crate) unnamed: &'static ModuleEntry,
  tables: RwLock<Tables>,
}

#[derive(Debug, Default)]
struct Tables {
  modules: Vec<&'static ModuleEntry>,
  /// By the name with slashes.
  packages: fxhash::FxHashMap<String, &'static PackageEntry>,
}

/// Why a module can't be defined.
pub(crate) enum Duplicate { Module, Package { name: String, of: &'static ModuleEntry } }

impl Modules {
  pub(crate) fn new() -> Self { Modules { unnamed: ModuleEntry::new(None), tables: RwLock::default() } }

  /// PackageEntryTable::get_system_packages, with slashes.
  pub(crate) fn packages_with_classes(&self) -> Vec<String> {
    self.tables.read().packages.iter().filter(|(_, package)| package.has_classes.load(Ordering::Acquire)).map(|(name, _)| name.clone()).collect()
  }

  /// The first module of the boot loader, before it is defined.
  pub(crate) fn add_java_base(&self) -> &'static ModuleEntry {
    let java_base = ModuleEntry::new(Some(JAVA_BASE));
    self.tables.write().modules.push(java_base);
    java_base
  }

  pub(crate) fn package(&self, name: &str) -> Option<&'static PackageEntry> { self.tables.read().packages.get(name).copied() }

  /// The module of a class of this loader.
  pub(crate) fn of_class(&self, class: &str) -> &'static ModuleEntry {
    package_of(class).and_then(|p| self.package(p)).map_or(self.unnamed, |p| p.module)
  }

  pub(crate) fn add_packages(&self, module: &'static ModuleEntry, packages: Vec<String>) {
    let mut tables = self.tables.write();
    for name in packages { tables.packages.entry(name).or_insert_with(|| PackageEntry::new(module)); }
  }

  /// Creates a module with its packages, unless another has the name or one of them.
  pub(crate) fn add(&self, name: &str, packages: Vec<String>) -> Result<&'static ModuleEntry, Duplicate> {
    let mut tables = self.tables.write();
    if tables.modules.iter().any(|m| m.name.as_deref() == Some(name)) { return Err(Duplicate::Module); }
    if let Some((name, of)) = packages.iter().find_map(|p| tables.packages.get(p).map(|entry| (p, entry.module))) {
      return Err(Duplicate::Package { name: name.clone(), of });
    }
    let module = ModuleEntry::new(Some(name));
    tables.modules.push(module);
    for name in packages { tables.packages.insert(name, PackageEntry::new(module)); }
    Ok(module)
  }

  /// The modules as roots of the collector. It has stopped all threads.
  pub(crate) fn collect_gc_roots(&self, roots: &mut Vec<*mut ju4>) {
    // SAFETY: no thread uses the table, and a stopped one can hold the lock.
    let tables = unsafe { &*self.tables.data_ptr() };
    roots.extend(tables.modules.iter().filter(|m| m.module() != 0).map(|m| m.module.as_ptr()));
  }
}

impl PackageEntry {
  fn new(module: &'static ModuleEntry) -> &'static PackageEntry {
    Box::leak(Box::new(PackageEntry { module, exports: RwLock::default(), has_classes: AtomicBool::new(false) }))
  }
}

/// ClassLoader::package_from_class_name. None: the unnamed package.
/// ClassLoader::package_from_class_name: of an array, that of its elements.
pub(crate) fn package_of(class: &str) -> Option<&str> {
  let class = match class.trim_start_matches('[') { element if element.len() < class.len() => element.strip_prefix('L')?, class => class };
  class.rsplit_once('/').map(|(package, _)| package)
}

/// The loaders in Java have their dictionaries for as long as the VM.
pub(crate) type Dictionaries = parking_lot::Mutex<Vec<&'static Dictionary>>;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_package_is_in_one_module_of_a_loader() {
    let modules = Modules::new();
    let a = modules.add("a", vec!["p".into(), "p/q".into()]).ok().unwrap();
    assert!(std::ptr::eq(modules.of_class("p/q/C"), a));
    assert!(std::ptr::eq(modules.of_class("q/C"), modules.unnamed));
    assert!(std::ptr::eq(modules.of_class("C"), modules.unnamed));
    assert!(matches!(modules.add("a", vec![]), Err(Duplicate::Module)));
    assert!(matches!(modules.add("b", vec!["r".into(), "p".into()]), Err(Duplicate::Package { name, .. }) if name == "p"));
    assert!(modules.package("r").is_none());
  }

  #[test]
  fn readable_and_exported() {
    let modules = Modules::new();
    let base = modules.add_java_base();
    let a = modules.add("a", vec!["p".into()]).ok().unwrap();
    let b = modules.add("b", vec![]).ok().unwrap();
    assert!(a.can_read(base) && !a.can_read(b) && modules.unnamed.can_read(a) && !a.can_read_all_unnamed());
    a.add_read(Some(b));
    a.add_read(None);
    assert!(a.can_read(b) && a.can_read_all_unnamed());
    let p = modules.package("p").unwrap();
    assert!(!p.is_exported_to(b) && !p.is_exported_to(modules.unnamed));
    p.export_to(Some(b));
    p.export_to_all_unnamed();
    assert!(p.is_exported_to(b) && p.is_exported_to(modules.unnamed) && !p.is_exported_to(base));
    p.export_to(None);
    assert!(p.is_exported_to(base));
  }
}
