//! The classes that a class loader has found (dictionary.cpp).

use std::borrow::Cow;

use crate::class_loader::class_file::ClassFile;
use crate::class_loader::loader::FxDashMap;

/// By name, what the VM calls the class: `classes_by_name` of the VM has the classes of all
/// loaders. A loader of Java code has one for as long as the VM.
///
/// The boot loader and the other built-in ones share one, as the VM reads their classes: it only has
/// those that aren't called as in their class files.
#[derive(Debug, Default)]
pub(crate) struct Dictionary {
  classes: FxDashMap<String, String>,
  pub(crate) is_built_in: bool,
}

impl Dictionary {
  /// It stays for as long as the VM.
  pub(crate) fn new(is_built_in: bool) -> &'static Dictionary {
    Box::leak(Box::new(Dictionary { classes: FxDashMap::default(), is_built_in }))
  }

  /// Dictionary::find_class: without the dimensions of an array.
  pub(crate) fn find(&self, name: &str) -> Option<String> { self.classes.get(name).map(|n| n.clone()) }

  /// What the VM calls the class or array class; the same name if the loader hasn't found it.
  pub(crate) fn vm_name(&self, name: String) -> String {
    let Some(element) = element_class(&name) else { return name };
    match self.classes.get(element) {
      Some(found) if *found != element => name.replacen(element, &found, 1),
      _ => name,
    }
  }

  /// Dictionary::add_klass. The class that is there already stays.
  pub(crate) fn add(&self, name: &str, vm_name: &str) -> String {
    self.classes.entry(name.to_owned()).or_insert_with(|| vm_name.to_owned()).clone()
  }
}

/// Between the name of a class and its address, if another loader has a class of that name.
const NAMESAKE: &str = "/#";
const ADDRESS_LENGTH: usize = 18;

/// The VM's name for another class called `name`.
pub(crate) fn namesake(name: &str, class: &ClassFile) -> String {
  format!("{name}{NAMESAKE}{:#0ADDRESS_LENGTH$x}", &raw const *class as usize)
}

/// Klass::name: a class name or descriptor as the class files have it, from one with the VM's names.
pub(crate) fn symbolic_name(vm_name: &str) -> Cow<'_, str> {
  let Some((start, mut rest)) = vm_name.split_once(NAMESAKE) else { return Cow::Borrowed(vm_name) };
  let mut name = start.to_owned();
  loop {
    rest = &rest[ADDRESS_LENGTH..];
    match rest.split_once(NAMESAKE) {
      Some((part, after)) => { name.push_str(part); rest = after; }
      None => { name.push_str(rest); return Cow::Owned(name); }
    }
  }
}

/// The class whose loader makes a class of this name. None: a primitive type or an array of one.
pub(crate) fn element_class(name: &str) -> Option<&str> {
  let element = name.trim_start_matches('[');
  if element.len() == name.len() { return (!crate::runtime::types::is_primitive(name)).then_some(name); }
  element.strip_prefix('L')?.strip_suffix(';')
}

impl ClassFile {
  /// Whether a loader in Java has defined it.
  pub(crate) fn is_of_java_loader(&self) -> bool { self.constant_pool.dictionary.is_some_and(|d| !d.is_built_in) }

  /// What the VM calls the class that this one calls `name`. None: its loader hasn't been asked for it.
  pub(crate) fn known_class<'a>(&self, name: &'a str) -> Option<Cow<'a, str>> {
    let Some(dictionary) = self.constant_pool.dictionary else { return Some(Cow::Borrowed(name)) };
    let Some(element) = element_class(name) else { return Some(Cow::Borrowed(name)) };
    if element == self.get_name() || element.contains(NAMESAKE) { return Some(Cow::Borrowed(name)); }
    let Some(found) = dictionary.find(element) else { return dictionary.is_built_in.then_some(Cow::Borrowed(name)) };
    Some(if found == element { Cow::Borrowed(name) } else { Cow::Owned(name.replacen(element, &found, 1)) })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn names_in_descriptors_are_those_of_the_class_files() {
    let class = ClassFile::create_array("[I".to_owned()).unwrap();
    let vm_name = namesake("a/B", &class);
    assert_ne!(vm_name, "a/B");
    assert_eq!(symbolic_name(&vm_name), "a/B");
    assert_eq!(symbolic_name(&format!("(I[L{vm_name};Lc/D;L{vm_name};)V")), "(I[La/B;Lc/D;La/B;)V");
    assert_eq!(symbolic_name("a/B"), "a/B");
  }

  #[test]
  fn elements_of_arrays() {
    assert_eq!(element_class("a/B"), Some("a/B"));
    assert_eq!(element_class("[[La/B;"), Some("a/B"));
    assert_eq!(element_class("[[I"), None);
    assert_eq!(element_class("int"), None);
  }
}
