//! The native libraries of the VM, and the functions in them that native methods are bound to.

use color_eyre::eyre::{eyre, Result};
use fxhash::FxHashMap as HashMap;
use libloading::Library;
use log::debug;
use std::ffi::c_void;

use crate::class_loader::class_file::ResolvedStaticEntry;

/// Shared by every Java thread: JNI calls resolve symbols (filling the cache)
/// and RegisterNatives/loadLibrary mutate the tables at run time, so each
/// table is behind its own lock. No lock is held across a call into native
/// code (JNI_OnLoad may RegisterNatives or load another library).
pub struct NativeLibManager {
  libraries: parking_lot::RwLock<Vec<Library>>,
  symbol_cache: parking_lot::RwLock<HashMap<String, *const c_void>>,
  /// Native bindings installed via JNI's RegisterNatives. Keyed by
  /// (class, method_name, descriptor). HotSpot stores these on the Klass;
  /// we keep a global map since our JVM has a single class loader. Checked
  /// before symbol_cache in find_symbol so JNA's JNI_OnLoad-registered
  /// `Java_com_sun_jna_Native_invoke*` bindings actually take effect.
  registered_natives: parking_lot::RwLock<HashMap<(String, String, String), *const c_void>>,
  /// Method::native_function, by class, name and descriptor of the method in the pool of
  /// strings that stay. None: no library has it. Empty after each change to the above.
  functions: parking_lot::RwLock<HashMap<[*const str; 3], Option<*const c_void>>>,
  /// The jfieldIDs of static fields, by class and index (InstanceKlass::jni_ids).
  static_field_ids: parking_lot::Mutex<HashMap<(usize, u16), Box<ResolvedStaticEntry>>>,
}

impl std::fmt::Debug for NativeLibManager {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("NativeLibManager")
      .field("libraries_count", &self.libraries.read().len())
      .finish()
  }
}

unsafe impl Send for NativeLibManager {}
unsafe impl Sync for NativeLibManager {}

impl NativeLibManager {
  pub fn new() -> Self {
    NativeLibManager {
      libraries: Default::default(),
      symbol_cache: Default::default(),
      registered_natives: Default::default(),
      functions: Default::default(),
      static_field_ids: Default::default(),
    }
  }

  /// JNI RegisterNatives binding-table accessors. Mirrors HotSpot's
  /// InstanceKlass::native_function_for() lookup.
  pub fn register_native(&self, class_name: &str, method: &str, sig: &str, fn_ptr: *const c_void) {
    debug!("[REG_NATIVE] {}.{}{} -> {:?}", class_name, method, sig, fn_ptr);
    self.registered_natives.write().insert(
      (class_name.to_string(), method.to_string(), sig.to_string()),
      fn_ptr,
    );
    self.functions.write().clear();
  }

  pub fn unregister_natives(&self, class_name: &str) {
    self.registered_natives.write().retain(|(class, ..), _| class != class_name);
    self.functions.write().clear();
  }

  /// InstanceKlass::jni_id_for. The entry stays as long as the VM.
  pub fn static_field_id(&self, field: ResolvedStaticEntry) -> *const ResolvedStaticEntry {
    &**self.static_field_ids.lock().entry((field.holder as usize, field.index)).or_insert_with(|| Box::new(field))
  }

  pub fn lookup_registered(&self, class_name: &str, method: &str, sig: &str) -> Option<*const c_void> {
    self.registered_natives.read().get(
      &(class_name.to_string(), method.to_string(), sig.to_string())
    ).copied()
  }

  /// dlopen `path` (HotSpot os::dll_load: RTLD_LAZY) and return the raw
  /// handle, which NativeLibraries.load stores in NativeLibraryImpl.handle for
  /// findEntry0's dlsym.
  pub fn load_library(&self, path: &str) -> Result<usize> {
    debug!("NativeLibManager: loading {}", path);
    let lib = unsafe { libloading::os::unix::Library::open(Some(path), libc::RTLD_LAZY | libc::RTLD_LOCAL) }
      .map_err(|e| eyre!("dlopen failed for {}: {}", path, e))?;
    let raw = lib.into_raw();
    let lib = unsafe { libloading::os::unix::Library::from_raw(raw) };
    self.libraries.write().push(Library::from(lib));
    self.functions.write().clear();
    Ok(raw as usize)
  }

  pub fn lib_count(&self) -> usize {
    self.libraries.read().len()
  }

  /// Build JNI mangled name: Java_package_Class_method
  pub fn build_jni_name(class_name: &str, method_name: &str) -> String {
    let mut result = String::from("Java_");
    result.push_str(&Self::escape_jni(class_name));
    result.push('_');
    result.push_str(&Self::escape_jni(method_name));
    result
  }

  /// Build long JNI name with parameter signature
  pub fn build_jni_name_long(class_name: &str, method_name: &str, descriptor: &str) -> String {
    let mut result = Self::build_jni_name(class_name, method_name);
    result.push_str("__");
    if let Some(start) = descriptor.find('(') {
      if let Some(end) = descriptor.find(')') {
        let params = &descriptor[start + 1..end];
        result.push_str(&Self::escape_jni(params));
      }
    }
    result
  }

  fn escape_jni(input: &str) -> String {
    let mut result = String::new();
    for c in input.chars() {
      match c {
        '/' => result.push('_'),
        '_' => result.push_str("_1"),
        ';' => result.push_str("_2"),
        '[' => result.push_str("_3"),
        c if c.is_ascii_alphanumeric() => result.push(c),
        c => result.push_str(&format!("_0{:04x}", c as u32)),
      }
    }
    result
  }

  /// The function that a native method is bound to.
  pub fn function_of(&self, method: [*const str; 3]) -> Option<*const c_void> {
    if let Some(&function) = self.functions.read().get(&method) { return function; }
    // Under the lock, so that what `register_native` clears isn't put back.
    let mut functions = self.functions.write();
    // SAFETY: strings of the pool.
    let [class, name, descriptor] = method.map(|s| unsafe { &*s });
    let function = self.find_symbol(class, name, descriptor);
    functions.insert(method, function);
    function
  }

  /// Look up a native function by JNI name in all loaded libraries.
  pub fn find_symbol(
    &self,
    class_name: &str,
    method_name: &str,
    descriptor: &str,
  ) -> Option<*const c_void> {
    // RegisterNatives bindings take precedence over symbol-name lookup.
    // HotSpot resolves to the registered fn_ptr first; only if no
    // RegisterNatives entry exists does it fall back to dlsym on the
    // mangled name. JNA depends on this — its JNI_OnLoad calls
    // RegisterNatives to wire `Java_com_sun_jna_Native_invoke*` to its
    // own internal C functions, and we need those to be invoked instead
    // of any same-named symbol that dlsym might find.
    if let Some(ptr) = self.lookup_registered(class_name, method_name, descriptor) {
      debug!("[SYMBOL] REGISTERED {}.{}{} -> {:?}", class_name, method_name, descriptor, ptr);
      return Some(ptr);
    }

    let short_name = Self::build_jni_name(class_name, method_name);

    if let Some(ptr) = self.lookup_symbol(&short_name) {
      return Some(ptr);
    }
    let long_name = Self::build_jni_name_long(class_name, method_name, descriptor);
    if let Some(ptr) = self.lookup_symbol(&long_name) {
      return Some(ptr);
    }

    if class_name.contains("jna") {
      debug!("[SYMBOL] NOT FOUND: '{}' or '{}' (libs={})", short_name, long_name, self.lib_count());
    }
    None
  }

  /// dlsym `name` across the loaded libraries, memoized in symbol_cache.
  fn lookup_symbol(&self, name: &str) -> Option<*const c_void> {
    if let Some(&ptr) = self.symbol_cache.read().get(name) {
      return Some(ptr);
    }
    let found = self.libraries.read().iter().find_map(|lib| {
      unsafe { lib.get::<*const c_void>(name.as_bytes()) }.ok().map(|sym| *sym)
    })?;
    debug!("[SYMBOL] FOUND {} at {:?}", name, found);
    self.symbol_cache.write().insert(name.to_string(), found);
    Some(found)
  }

  /// Calls a C function with up to 8 integers or pointers.
  pub unsafe fn call_native(fn_ptr: *const c_void, args: &[u64]) -> i64 {
    type Fn0 = unsafe extern "C" fn() -> u64;
    type Fn1 = unsafe extern "C" fn(u64) -> u64;
    type Fn2 = unsafe extern "C" fn(u64, u64) -> u64;
    type Fn3 = unsafe extern "C" fn(u64, u64, u64) -> u64;
    type Fn4 = unsafe extern "C" fn(u64, u64, u64, u64) -> u64;
    type Fn5 = unsafe extern "C" fn(u64, u64, u64, u64, u64) -> u64;
    type Fn6 = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64;
    type Fn7 = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64) -> u64;
    type Fn8 = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;

    let raw = match args.len() {
      0 => std::mem::transmute::<*const c_void, Fn0>(fn_ptr)(),
      1 => std::mem::transmute::<*const c_void, Fn1>(fn_ptr)(args[0]),
      2 => std::mem::transmute::<*const c_void, Fn2>(fn_ptr)(args[0], args[1]),
      3 => std::mem::transmute::<*const c_void, Fn3>(fn_ptr)(args[0], args[1], args[2]),
      4 => std::mem::transmute::<*const c_void, Fn4>(fn_ptr)(args[0], args[1], args[2], args[3]),
      5 => std::mem::transmute::<*const c_void, Fn5>(fn_ptr)(args[0], args[1], args[2], args[3], args[4]),
      6 => std::mem::transmute::<*const c_void, Fn6>(fn_ptr)(args[0], args[1], args[2], args[3], args[4], args[5]),
      7 => std::mem::transmute::<*const c_void, Fn7>(fn_ptr)(args[0], args[1], args[2], args[3], args[4], args[5], args[6]),
      8 => std::mem::transmute::<*const c_void, Fn8>(fn_ptr)(args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7]),
      _ => panic!("native call with {} args not supported", args.len()),
    };

    raw as i64
  }

  /// The JNI_OnLoad of the library that was loaded last.
  pub fn jni_onload(&self) -> Option<unsafe extern "C" fn(*const c_void, *mut c_void) -> i32> {
    // SAFETY: its type is that of jni.h.
    unsafe { self.libraries.read().last()?.get(b"JNI_OnLoad").ok().map(|f| *f) }
  }
}

// RegisterNatives unit tests. These don't need a real JVM or loaded
// dylib — they validate the in-memory binding table semantics that
// JNA depends on (HotSpot stores the same triple → fn_ptr mapping).
#[cfg(test)]
mod register_natives_tests {
  use super::*;

  /// Two arbitrary fn-pointer addresses we can compare to. The functions
  /// themselves are never called from these tests; we only care about
  /// whether the registry hands back the right pointer for each key.
  unsafe extern "C" fn dummy_a() -> u64 { 0xAAAA }
  unsafe extern "C" fn dummy_b() -> u64 { 0xBBBB }

  fn ptr_a() -> *const c_void { dummy_a as *const c_void }
  fn ptr_b() -> *const c_void { dummy_b as *const c_void }

  #[test]
  fn registers_and_looks_up_one_method() {
    let mgr = NativeLibManager::new();
    mgr.register_native("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I", ptr_a());
    let got = mgr.lookup_registered("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I");
    assert_eq!(got, Some(ptr_a()),
      "register_native then lookup_registered with same triple must return the registered pointer");
  }

  #[test]
  fn lookup_distinct_overloads_by_signature() {
    // JNA has Native.invokeInt and Native.invokeLong with different
    // signatures — both must map to their own pointers.
    let mgr = NativeLibManager::new();
    mgr.register_native("com/sun/jna/Native", "invokeInt",  "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I", ptr_a());
    mgr.register_native("com/sun/jna/Native", "invokeLong", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J", ptr_b());
    assert_eq!(mgr.lookup_registered("com/sun/jna/Native", "invokeInt",  "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I"), Some(ptr_a()));
    assert_eq!(mgr.lookup_registered("com/sun/jna/Native", "invokeLong", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J"), Some(ptr_b()));
  }

  #[test]
  fn lookup_returns_none_for_unregistered() {
    let mgr = NativeLibManager::new();
    assert_eq!(mgr.lookup_registered("com/sun/jna/Native", "invokeInt", "()V"), None);
  }

  #[test]
  fn re_register_replaces_pointer() {
    // RegisterNatives spec: subsequent calls with the same triple
    // overwrite the previous binding. Used by libraries that re-load
    // and re-register their natives.
    let mgr = NativeLibManager::new();
    mgr.register_native("X", "m", "()V", ptr_a());
    mgr.register_native("X", "m", "()V", ptr_b());
    assert_eq!(mgr.lookup_registered("X", "m", "()V"), Some(ptr_b()),
      "second register call must overwrite, not coexist");
  }

  #[test]
  fn find_symbol_prefers_registered_over_dlsym() {
    // The bug we're protecting against: before the fix, find_symbol
    // returned a same-named symbol from the loaded lib even when
    // RegisterNatives had bound a different pointer for that triple.
    // This test only exercises the in-memory branch (no dlsym path)
    // because NativeLibManager has no loaded libraries here — but
    // that's exactly the case where RegisterNatives must still win.
    let mgr = NativeLibManager::new();
    mgr.register_native("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I", ptr_a());
    let got = mgr.find_symbol("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I");
    assert_eq!(got, Some(ptr_a()),
      "find_symbol must consult the registered table FIRST — JNA depends on this resolution order");
  }

  #[test]
  fn distinct_classes_distinct_bindings() {
    // Two classes register a method with the same name+sig — bindings
    // must be keyed on class too.
    let mgr = NativeLibManager::new();
    mgr.register_native("com/foo/A", "f", "()V", ptr_a());
    mgr.register_native("com/foo/B", "f", "()V", ptr_b());
    assert_eq!(mgr.lookup_registered("com/foo/A", "f", "()V"), Some(ptr_a()));
    assert_eq!(mgr.lookup_registered("com/foo/B", "f", "()V"), Some(ptr_b()));
  }

  /// JNINativeMethod[] layout — the array passed by JNI_OnLoad to
  /// RegisterNatives. The 24-byte stride and the 0/8/16 offsets to
  /// (name, signature, fnPtr) are wired into jni_register_natives'
  /// pointer math; if anyone "tidies" that layout, this test catches it.
  #[repr(C)]
  struct JNINativeMethod {
    name: *const i8,
    signature: *const i8,
    fn_ptr: *const c_void,
  }

  #[test]
  fn jni_native_method_layout_is_24_bytes_on_64bit() {
    assert_eq!(std::mem::size_of::<JNINativeMethod>(), 24);
    assert_eq!(std::mem::offset_of!(JNINativeMethod, name), 0);
    assert_eq!(std::mem::offset_of!(JNINativeMethod, signature), 8);
    assert_eq!(std::mem::offset_of!(JNINativeMethod, fn_ptr), 16);
  }
}

/// Whether dlopen-ing `path` would load HotSpot's own libjvm, directly or via a
/// DT_NEEDED / LC_LOAD_DYLIB dependency that lives next to it (the JDK's
/// libjava, libnet, libnio, ... all do). jvmcraft *is* the JVM: those
/// libraries' JNI natives are implemented in Rust and they must not be
/// opened, or a second VM would be loaded into the process. Every other
/// library (e.g. libsyslookup, which exists only to be dlsym'd for the FFM
/// default lookup) is dlopen-ed exactly as HotSpot's JVM_LoadLibrary does.
pub fn needs_libjvm(path: &str) -> bool {
  let mut seen = std::collections::HashSet::new();
  needs_libjvm_rec(std::path::Path::new(path), &mut seen)
}

fn needs_libjvm_rec(path: &std::path::Path, seen: &mut std::collections::HashSet<std::path::PathBuf>) -> bool {
  if !seen.insert(path.to_path_buf()) { return false; }
  let Ok(data) = std::fs::read(path) else { return false };
  let dir = path.parent().unwrap_or(std::path::Path::new("."));
  for dep in needed_libraries(&data) {
    let file = dep.rsplit('/').next().unwrap_or(&dep);
    if file.starts_with("libjvm.") { return true; }
    let sibling = dir.join(file);
    if sibling.is_file() && needs_libjvm_rec(&sibling, seen) { return true; }
  }
  false
}

/// DT_NEEDED (ELF) or LC_LOAD_DYLIB-family (Mach-O) entries of a library image.
fn needed_libraries(data: &[u8]) -> Vec<String> {
  use object::FileKind;
  match FileKind::parse(data) {
    Ok(FileKind::Elf64) => elf_needed::<object::elf::FileHeader64<object::Endianness>>(data),
    Ok(FileKind::Elf32) => elf_needed::<object::elf::FileHeader32<object::Endianness>>(data),
    Ok(FileKind::MachO64) => macho_needed::<object::macho::MachHeader64<object::Endianness>>(data),
    Ok(FileKind::MachO32) => macho_needed::<object::macho::MachHeader32<object::Endianness>>(data),
    _ => None,
  }
  .unwrap_or_default()
}

fn elf_needed<E: object::read::elf::FileHeader<Endian = object::Endianness>>(data: &[u8]) -> Option<Vec<String>> {
  use object::read::elf::{Dyn, SectionHeader};
  let hdr = E::parse(data).ok()?;
  let endian = hdr.endian().ok()?;
  let sections = hdr.sections(endian, data).ok()?;
  let mut out = Vec::new();
  for section in sections.iter() {
    if let Some((dyns, link)) = section.dynamic(endian, data).ok()? {
      let strings = sections.strings(endian, data, link).ok()?;
      for d in dyns {
        if d.d_tag(endian).into() == object::elf::DT_NEEDED {
          if let Ok(name) = d.string(endian, strings) {
            out.push(String::from_utf8_lossy(name).into_owned());
          }
        }
      }
    }
  }
  Some(out)
}

fn macho_needed<M: object::read::macho::MachHeader<Endian = object::Endianness>>(data: &[u8]) -> Option<Vec<String>> {
  use object::macho;
  use object::read::macho::LoadCommandVariant;
  let hdr = M::parse(data, 0).ok()?;
  let endian = hdr.endian().ok()?;
  let mut cmds = hdr.load_commands(endian, data, 0).ok()?;
  let mut out = Vec::new();
  while let Ok(Some(cmd)) = cmds.next() {
    if cmd.cmd() == macho::LC_ID_DYLIB { continue; }
    if let Ok(LoadCommandVariant::Dylib(d)) = cmd.variant() {
      if let Ok(name) = cmd.string(endian, d.dylib.name) {
        out.push(String::from_utf8_lossy(name).into_owned());
      }
    }
  }
  Some(out)
}

#[cfg(test)]
mod needs_libjvm_tests {
  use super::needs_libjvm;

  fn jdk_lib(name: &str) -> String {
    let home = crate::runtime::arguments::java_home();
    let ext = if cfg!(target_os = "macos") { "dylib" } else { "so" };
    format!("{home}/lib/lib{name}.{ext}")
  }

  /// libjava links libjvm directly; libnet/libnio only through libjava. All
  /// of them must stay un-opened (their natives are jvmcraft's own).
  #[test]
  fn jdk_jni_libraries_need_libjvm() {
    for name in ["java", "net", "nio", "zip"] {
      assert!(needs_libjvm(&jdk_lib(name)), "lib{name} should need libjvm");
    }
  }

  /// libsyslookup only links libc/libm/libdl: it must be dlopen-ed so the
  /// FFM default lookup (Linker.defaultLookup) can dlsym through it.
  #[test]
  fn syslookup_does_not_need_libjvm() {
    assert!(!needs_libjvm(&jdk_lib("syslookup")));
  }
}
