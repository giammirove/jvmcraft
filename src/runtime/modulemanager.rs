use crate::utils::{dotclass_to_class, ju4};
use color_eyre::eyre::{eyre, OptionExt, Result};
use fxhash::FxHashMap as HashMap;

// Mirrors HotSpot's ModuleEntry (moduleEntry.hpp): the module's java.lang.Module
// oop is the ONLY oop held, as an `OopHandle _module` (a GC-rooted handle, updated
// in place on a move). Everything else is keyed by the module's NAME (HotSpot's
// `Symbol* _name`), and the reads list holds other modules by NAME (HotSpot holds
// `ModuleEntry*` — a stable struct pointer, NOT a module oop). So NO field here is
// keyed by, or stores, a raw movable oop ADDRESS except `obj_ref`, which is a GC
// root (collect_gc_roots). This removes the oop-address-keyed side-table hazard
// that a moving/copying GC corrupts, and with it the need for rehash_after_gc.
// See moduleEntry.hpp.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct Module {
  obj_ref: ju4, // java.lang.Module oop — the OopHandle analog (rooted, GC-updated)
  is_open: bool,
  /// The boot loader has defined it.
  is_boot: bool,
  version: Option<String>,
  name: String,
  location: String,
  packages: Vec<String>,

  read: Vec<String>, // NAMES of readable modules (HotSpot: GrowableArray<ModuleEntry*>)

  exports_all: Vec<String>, // list of packages exported to all

  exports: HashMap<String, Vec<String>>, // target module NAME -> exported packages
}

impl Module {
  pub(crate) fn add_read(&mut self, mod_name: String) {
    if !self.has_read(&mod_name) {
      self.read.push(mod_name)
    }
  }

  pub(crate) fn has_read(&mut self, mod_name: &String) -> bool {
    self.read.contains(mod_name)
  }

  pub(crate) fn has_export_all(&mut self, exp: &String) -> bool {
    self.exports_all.contains(exp)
  }

  pub(crate) fn add_export_all(&mut self, exp: String) {
    if !self.has_export_all(&exp) {
      self.exports_all.push(exp)
    }
  }

  pub(crate) fn add_export_to_module(&mut self, mod_name: String, exp: String) {
    let packages = self.exports.entry(mod_name).or_default();
    if !packages.contains(&exp) {
      packages.push(exp);
    }
  }
}

// HotSpot's ModuleEntryTable is `ResourceHashtable<SymbolHandle, ModuleEntry*>` —
// keyed by module NAME (Symbol), value a stable ModuleEntry*. We mirror that:
// `modules` keyed by module name; the reverse maps carry module NAMES, not oops.
// The only oop is each Module.obj_ref, a GC root. No oop-address key anywhere, so
// a moving GC needs no rehash of these tables.
//
// The tables are shared by every Java thread (defineModule0, addReads0,
// addExports0 mutate them at run time while class loading and mirror creation
// read them), so they live behind one lock — HotSpot's Module_lock. Lookups
// hand back an owned ModuleHandle, never a reference into the locked tables.
#[derive(Debug, Default)]
struct Tables {
  modules: HashMap<String, Module>, // key = module NAME, value = module
  rev_mapping: HashMap<String, String>, // key = package or class name, value = module NAME
  name2mod: HashMap<String, String>,    // key = module name, value = module NAME (identity; kept for the pre-register/registered distinction)
}

#[derive(Debug)]
pub(crate) struct ModuleManager {
  tables: parking_lot::RwLock<Tables>,
}

/// What a lookup yields about one module (HotSpot callers read these off the
/// ModuleEntry*): its java.lang.Module oop, its name and its location.
#[derive(Debug, Clone)]
pub(crate) struct ModuleHandle {
  obj_ref: ju4,
  name: String,
  location: String,
}

impl ModuleHandle {
  fn of(m: &Module) -> Self {
    ModuleHandle { obj_ref: m.obj_ref, name: m.name.clone(), location: m.location.clone() }
  }
  pub(crate) fn get_obj_ref(&self) -> ju4 { self.obj_ref }
  pub(crate) fn get_name(&self) -> &str { &self.name }
  pub(crate) fn get_location(&self) -> &str { &self.location }
}

/// The module a class of an unregistered package belongs to: the unnamed
/// module (HotSpot: a package not in any named module is in the defining
/// loader's unnamed module).
const UNNAMED: &str = "unnamed";

impl ModuleManager {
  pub(crate) fn new() -> Self {
    ModuleManager { tables: parking_lot::RwLock::new(Tables::default()) }
  }

  pub(crate) fn add(
    &self,
    obj_ref: ju4,
    module_name: &str,
    is_open: bool,
    is_boot: bool,
    version: Option<String>,
    location: String,
    packages: Vec<String>,
  ) {
    let mut t = self.tables.write();
    for p in &packages {
      // Store in slash format — defineModule0 is authoritative. Value = module NAME.
      let package = p.replace('.', "/");
      if is_classpath_module(module_name) || is_boot_append(module_name) {
        // The first entry of the class path that has a class is the one that counts.
        t.rev_mapping.entry(package).or_insert_with(|| module_name.to_owned());
      } else {
        t.rev_mapping.insert(package, module_name.to_owned());
      }
    }

    t.name2mod.insert(module_name.to_owned(), module_name.to_owned());

    t.modules.insert(
      module_name.to_owned(),
      Module {
        obj_ref,
        is_open,
        is_boot,
        version,
        name: module_name.to_owned(),
        location,
        packages,
        read: vec![],
        exports_all: vec![],
        exports: Default::default(),
      },
    );
  }

  pub(crate) fn register_packages(&self, module_name: &str, packages: &[String]) {
    // Pre-register package → module NAME mapping so class loading can find the
    // module. The module's oop is set when add() is called; the name is stable.
    let mut t = self.tables.write();
    t.name2mod.entry(module_name.to_owned()).or_insert_with(|| module_name.to_owned());
    for p in packages {
      t.rev_mapping.entry(p.replace('.', "/")).or_insert_with(|| module_name.to_owned());
    }
  }

  pub(crate) fn get_by_name(&self, name: &str) -> Result<ModuleHandle> {
    self.tables.read()
      .modules
      .get(name)
      .map(ModuleHandle::of)
      .ok_or_eyre(eyre!("module not found with name {}", name))
  }

  /// Run `f` on the named module under the lock (addReads0/addExports0).
  pub(crate) fn with_module_mut<R>(&self, name: &str, f: impl FnOnce(&mut Module) -> R) -> Result<R> {
    let mut t = self.tables.write();
    let m = t.modules.get_mut(name).ok_or_eyre(eyre!("module not found with name {}", name))?;
    Ok(f(m))
  }

  /// ModuleEntryTable's unnamed module of the boot loader (BootLoader.setBootLoaderUnnamedModule0).
  pub(crate) fn set_boot_unnamed_module(&self, module: ju4) {
    for m in self.tables.write().modules.values_mut().filter(|m| is_boot_append(&m.name)) { m.obj_ref = module; }
  }

  /// Of all modules, sorted.
  pub(crate) fn names(&self) -> Vec<String> {
    let mut names: Vec<_> = self.tables.read().modules.keys().cloned().collect();
    names.sort();
    names
  }

  /// The class path at the end, in its order.
  pub(crate) fn get_all_locations(&self) -> Vec<String> {
    let t = self.tables.read();
    let mut modules: Vec<_> = t.modules.values().collect();
    modules.sort_by_key(|m| class_path_index(&m.name));
    modules.into_iter().map(|m| m.location.clone()).collect()
  }

  /// (module oop, location) for every registered module — for service registration
  /// (register_module_services) which needs the oop (to update descriptor fields)
  /// and the location (to parse `provides`). Avoids an oop-keyed lookup: the pair
  /// comes straight from the name-keyed table.
  pub(crate) fn all_ref_and_location(&self) -> Vec<(ju4, String)> {
    self.tables.read().modules.values()
      .filter(|m| m.obj_ref != 0)
      .map(|m| (m.obj_ref, m.location.clone()))
      .collect()
  }

  /// GC root collection: a mutable pointer to each module's `obj_ref` (its
  /// java.lang.Module oop — the ONLY oop the manager holds, the OopHandle analog),
  /// so a moving collector updates it in place. No other field references a module
  /// by oop (reads/exports/rev_mapping/name2mod are all keyed/valued by NAME), so
  /// there is nothing else to root and nothing to rehash.
  /// Runs inside a stop-the-world pause: no Java thread holds or takes the lock,
  /// and the table cannot change while the collector holds these pointers.
  pub(crate) fn collect_gc_roots(&self, roots: &mut Vec<*mut ju4>) {
    let t = unsafe { &mut *self.tables.data_ptr() };
    for module in t.modules.values_mut() {
      if module.obj_ref != 0 {
        roots.push(&mut module.obj_ref as *mut ju4);
      }
    }
  }

  /// The module of `class_name`: its package's module (defineModule0
  /// registers packages; boot modules register their class names), else the
  /// unnamed module.
  pub(crate) fn get_module_by_class(&self, class_name: &str) -> Result<ModuleHandle> {
    let class_name = &dotclass_to_class(class_name);
    // An array class is in the module of its elements.
    let class_name = &match class_name.trim_start_matches('[') {
      element if element.len() == class_name.len() => class_name.to_owned(),
      element => element.strip_prefix('L').map_or("java/lang/Object", |e| e.trim_end_matches(';')).to_owned(),
    };
    let t = self.tables.read();
    let mod_name = class_name.rfind('/')
      .and_then(|i| t.rev_mapping.get(&class_name[..i]))
      .or_else(|| t.rev_mapping.get(class_name.as_str()))
      .map(|s| s.as_str())
      .unwrap_or(UNNAMED);
    t.modules.get(mod_name)
      .map(ModuleHandle::of)
      .ok_or_eyre(eyre!("module not found for class {}", class_name))
  }

  /// Whether the boot loader looks for `class_name`: in its modules only. Until the first is
  /// defined there is no other loader.
  pub(crate) fn is_boot_class(&self, class_name: &str) -> bool {
    let Ok(module) = self.get_module_by_class(class_name) else { return true };
    let t = self.tables.read();
    t.modules.get(&module.name).is_some_and(|m| m.is_boot) || !t.modules.contains_key("java.base")
  }

  /// Name and version of `class_name`'s module if it is a named one.
  pub(crate) fn named_module_of(&self, class_name: &str) -> Option<(String, Option<String>)> {
    let name = self.get_module_by_class(class_name).ok()?.name;
    if name == UNNAMED || is_classpath_module(&name) || is_boot_append(&name) { return None; }
    let version = self.tables.read().modules.get(&name)?.version.clone();
    Some((name, version))
  }

  /// HotSpot ClassLoader::get_system_package: the boot loader's package table
  /// only — a `jrt:/<module>` location for a package in a real boot-layer
  /// (jimage) module, else None. App-classpath packages (the unnamed module,
  /// the user classpath entries) are NOT in the boot loader's table, so they
  /// must return None here: returning `jrt:/unnamed` makes the JDK's
  /// BootLoader$PackageHelper.findModule do `findLoadedModule("unnamed")`,
  /// which throws `InternalError: <name> not loaded`. Boot modules are the
  /// named jimage modules (java.*/jdk.*/...); the unnamed module and the
  /// `usermodule`/`usermodule$N` classpath entries are not.
  pub(crate) fn boot_package_location(&self, package_name: &str) -> Option<String> {
    let t = self.tables.read();
    let Some(mod_name) = t.rev_mapping.get(package_name) else {
      // Of -Xbootclasspath/a: the entry that has it.
      let is_in = |class: &String| class.strip_prefix(package_name).is_some_and(|rest| rest.starts_with('/') && !rest[1..].contains('/'));
      let mut entries: Vec<_> = t.modules.values().filter(|m| is_boot_append(&m.name) && m.packages.iter().any(is_in)).collect();
      entries.sort_by_key(|m| boot_append_index(&m.name));
      return entries.first().map(|m| m.location.clone());
    };
    if !t.modules.get(mod_name).is_some_and(|m| m.is_boot) { return None; }
    // Named boot-layer module → jrt:/<module>, as findLoadedModule expects.
    Some(format!("jrt:/{mod_name}"))
  }
}

/// Is `mod_name` one of jvmcraft's classpath entries? The classpath is
/// registered one module per entry: the first is `usermodule`, the rest
/// `usermodule$N` (JavaThread::bootstrap_user_module). In HotSpot every
/// -cp entry belongs to the one application class loader, so all of them are
/// "user" classes: their mirrors carry the app loader, their packages are
/// defined in it, and none are in the boot loader's package table.
pub(crate) fn is_classpath_module(mod_name: &str) -> bool {
  mod_name == "usermodule" || mod_name.starts_with("usermodule$")
}

/// The entries of -Xbootclasspath/a are one module each, too. They are the unnamed module of the boot loader.
pub(crate) const BOOT_APPEND: &str = "bootappend";
pub(crate) fn is_boot_append(mod_name: &str) -> bool { boot_append_index(mod_name).is_some() }
fn boot_append_index(mod_name: &str) -> Option<usize> {
  let rest = mod_name.strip_prefix(BOOT_APPEND)?;
  if rest.is_empty() { Some(0) } else { rest.strip_prefix('$')?.parse().ok() }
}

/// Which entry of the class path a module is.
fn class_path_index(mod_name: &str) -> Option<usize> {
  if !is_classpath_module(mod_name) { return None; }
  Some(mod_name.strip_prefix("usermodule$").and_then(|n| n.parse().ok()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_register_packages_pre_populates() {
    let mm = ModuleManager::new();
    mm.register_packages("java.base", &["java/lang".to_string(), "java/util".to_string()]);
    let t = mm.tables.read();
    // name2mod should have the module
    assert!(t.name2mod.contains_key("java.base"));
    // rev_mapping should have the packages
    assert!(t.rev_mapping.contains_key("java/lang"));
    assert!(t.rev_mapping.contains_key("java/util"));
  }

  #[test]
  fn test_add_module_after_register() {
    let mm = ModuleManager::new();
    mm.register_packages("test.mod", &["com/test".to_string()]);
    mm.add(42, "test.mod", true, true, None, "/path".to_string(), vec!["com/test".to_string()]);
    // After add, the tables map to the module NAME (Part C: name-keyed, not oop).
    {
      let t = mm.tables.read();
      assert_eq!(t.name2mod.get("test.mod").unwrap(), "test.mod");
      assert_eq!(t.rev_mapping.get("com/test").unwrap(), "test.mod");
    }
    // The module's oop is stored as its (rooted) obj_ref value.
    assert_eq!(mm.get_by_name("test.mod").unwrap().get_obj_ref(), 42);
  }

  #[test]
  fn test_get_module_by_class() {
    let mm = ModuleManager::new();
    mm.add(10, "java.base", true, true, None, "/jmods".to_string(), vec!["java/lang".to_string()]);
    let module = mm.get_module_by_class("java/lang/String").unwrap();
    assert_eq!(module.get_name(), "java.base");
  }

  #[test]
  fn test_first_class_path_entry_counts() {
    let mm = ModuleManager::new();
    let names = ["usermodule", "usermodule$1", "usermodule$2", "usermodule$10"];
    for name in names { mm.add(0, name, true, false, None, format!("/{name}"), vec!["a.b".to_string()]); }
    mm.add(10, "java.base", true, true, None, "/base".to_string(), vec!["java/lang".to_string()]);
    assert_eq!(mm.get_module_by_class("a/b/C").unwrap().get_name(), "usermodule");
    assert_eq!(mm.get_all_locations(), ["/base", "/usermodule", "/usermodule$1", "/usermodule$2", "/usermodule$10"]);
  }

  #[test]
  fn test_get_module_by_class_not_found() {
    let mm = ModuleManager::new();
    assert!(mm.get_module_by_class("com/unknown/Foo").is_err());
  }
}
