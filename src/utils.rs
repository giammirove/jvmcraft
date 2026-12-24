use std::{
  io,
  sync::atomic::{AtomicU64, Ordering},
};

use color_eyre::eyre::Result;
use walkdir::WalkDir;

use crate::runtime::*;

#[allow(non_camel_case_types)]
pub type ju1 = u8;

#[allow(non_camel_case_types)]
pub type ju2 = u16;

#[allow(non_camel_case_types)]
pub type ju4 = u64;

#[allow(non_camel_case_types)]
pub type ju8 = u64;

static NONCE: AtomicU64 = AtomicU64::new(0);

// Identity hashes come from per-thread blocks of the counter, so that threads
// don't contend for it. Blocks are disjoint, as the hashes should differ.
const HASH_BLOCK: u64 = 1 << 20;
thread_local! {
  static HASH_NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
  static HASH_END: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline(always)]
fn next_hash_nonce() -> u64 {
  HASH_NEXT.with(|next| {
    let n = next.get();
    if n < HASH_END.with(|e| e.get()) {
      next.set(n + 1);
      n
    } else {
      // Block exhausted (or first use): claim a fresh disjoint block.
      let base = NONCE.fetch_add(HASH_BLOCK, Ordering::Relaxed);
      HASH_END.with(|e| e.set(base + HASH_BLOCK));
      next.set(base + 1);
      base
    }
  })
}

/// A new identity hash (HotSpot get_next_hash): a counter, mixed. Not 0, which
/// means that an object has none yet.
pub fn next_identity_hash() -> u32 {
  let n = next_hash_nonce() as u32;
  let mut x = n.wrapping_add(0x9E3779B9);
  x ^= x >> 16;
  x = x.wrapping_mul(0x45D9F3B);
  x ^= x >> 16;
  match x & crate::runtime::types::Oop::HASH_MASK { 0 => 0xBAD, hash => hash }
}

#[macro_export]
macro_rules! notimpl {
    () => {
        panic!("not implemented")
    };
    ($msg: expr) => {
        panic!("not implemented: {}", $msg)
    };
    ($($arg:tt)*) => {
        panic!("not implemented: {}", format!($($arg)*))
    };
}

/// Fatal JVM-internal error — our bug, not recoverable.
/// Panics immediately with structured context. Never allocates into Result.
#[macro_export]
macro_rules! internal_error {
    (method_not_found, $class:expr, $method:expr, $desc:expr) => {
        panic!("[JVM_INTERNAL] MethodNotFound: {}.{}{}", $class, $method, $desc)
    };
    (code_not_found, $class:expr, $method:expr, $desc:expr) => {
        panic!("[JVM_INTERNAL] CodeNotFound: {}.{}{}", $class, $method, $desc)
    };
    (wrong_instance, $expected:expr, $ref:expr) => {
        panic!("[JVM_INTERNAL] WrongInstance: expected {} at ref {}", $expected, $ref)
    };
    (native_not_impl, $class:expr, $method:expr, $desc:expr) => {
        panic!("[JVM_INTERNAL] NativeNotImplemented: {}.{}{}", $class, $method, $desc)
    };
    ($($arg:tt)*) => {
        panic!("[JVM_INTERNAL] {}", format!($($arg)*))
    };
}

pub trait ParseInfo<T> {
  fn parse(bytes: &[u8]) -> Result<T>;
}

#[allow(dead_code)]
pub fn get_slice(v: &[u8], start: usize, size: usize) -> &[u8] {
  &v[start..(start + size)]
}

#[allow(dead_code)]
pub fn get_slice_arr(v: &[u8], start: usize, size: usize) -> &[u8] {
  &v[start..(start + size)]
}

#[allow(dead_code)]
pub fn ju2_from_bytes(bytes: &[u8]) -> Result<ju2> {
  Ok(u16::from_be_bytes(bytes.try_into()?) as ju2)
}

#[allow(dead_code)]
pub fn ju4_from_bytes(bytes: &[u8]) -> Result<ju4> {
  Ok(u32::from_be_bytes(bytes.try_into()?) as ju4)
}

#[inline]
pub fn get_default_value(class_name: &str) -> types::Slot {
  match class_name {
    "Z" | "C" | "B" | "S" | "I" => types::Slot::int(0),
    "F" => types::Slot::float(0.0),
    "D" => types::Slot::double(0.0),
    "J" => types::Slot::long(0),
    _ => types::Slot::NULL,
  }
}


/// Thread-local errno, portable across libc spellings: macOS/BSD `__error()`,
/// Linux/glibc `__errno_location()`. HotSpot reads errno the same way after
/// every failed syscall (os::*). Always call IMMEDIATELY after the failing
/// call — any intervening libc call may clobber it.
#[inline]
pub(crate) fn errno() -> i32 {
  #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
  unsafe { *libc::__error() }
  #[cfg(any(target_os = "linux", target_os = "android", target_os = "emscripten"))]
  unsafe { *libc::__errno_location() }
}

/// strerror
pub(crate) fn error_string(errno: i32) -> String {
  // SAFETY: strerror returns a string, which stays until the next call on this thread.
  unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }.to_string_lossy().into_owned()
}

/// The class library has the numbers of Linux compiled in (UnixConstants); those of WebAssembly are others.
#[cfg(target_family = "wasm")]
const LINUX_ERRNO: [u8; 76] = [
  0, 7, 13, 98, 99, 97, 11, 114, 9, 74, 16, 125, 10, 103, 111, 104, 35, 89, 33, 122, 17, 14, 27, 113, 43, 84, 115, 4, 22, 5, 106, 21, 40,
  24, 31, 90, 72, 36, 100, 102, 101, 23, 105, 19, 2, 8, 37, 67, 12, 42, 92, 28, 38, 107, 20, 39, 131, 88, 0, 25, 6, 75, 130, 1, 32, 71, 93,
  91, 34, 30, 29, 3, 116, 110, 26, 18,
];

/// An errno as Java knows it.
pub(crate) fn errno_for_java(errno: i32) -> i32 {
  #[cfg(target_family = "wasm")]
  if let Some(&number) = LINUX_ERRNO.get(errno as usize) { return number as i32; }
  errno
}

/// `errno_for_java`, the other way.
pub(crate) fn errno_from_java(errno: i32) -> i32 {
  #[cfg(target_family = "wasm")]
  if let Some(number) = LINUX_ERRNO.iter().position(|&number| number as i32 == errno) { return number as i32; }
  errno
}

/// Set thread-local errno (portable twin of `errno()`); used to clear errno
/// before a syscall whose failure is detected via errno rather than rc.
#[inline]
pub(crate) fn set_errno(val: i32) {
  #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
  unsafe { *libc::__error() = val; }
  #[cfg(any(target_os = "linux", target_os = "android", target_os = "emscripten"))]
  unsafe { *libc::__errno_location() = val; }
}

#[inline]
#[allow(dead_code)]
pub(crate) fn pause() {
  let mut input = String::new();

  println!("[>] pause ... ");
  io::stdin().read_line(&mut input).unwrap();
}

pub(crate) fn get_return_type_descriptor(desc: &str) -> String {
  descriptor_to_classname(desc.split(')').nth(1).unwrap())
}

/// First byte of a method descriptor's return type, allocation-free. Returns
/// `b'V'` for void, `b'J'`/`b'D'` for cat-2, `b'L'`/`b'['` for refs, etc.
/// On the MH/concat hot path the only questions asked of the return type are
/// "is it void?" and "is it cat-2?" — both answerable from this byte without
/// the `String` that `get_return_type_descriptor` allocates.
#[inline]
pub(crate) fn return_type_byte(desc: &str) -> u8 {
  let bytes = desc.as_bytes();
  // Return type starts right after the ')'.
  match bytes.iter().rposition(|&b| b == b')') {
    Some(close) if close + 1 < bytes.len() => bytes[close + 1],
    _ => b'V',
  }
}

/// True if the descriptor's return type is `void` (allocation-free).
#[inline]
pub(crate) fn return_is_void(desc: &str) -> bool {
  return_type_byte(desc) == b'V'
}

/// True if the descriptor's return type is cat-2 (long/double), allocation-free.
#[inline]
pub(crate) fn return_is_cat2(desc: &str) -> bool {
  matches!(return_type_byte(desc), b'J' | b'D')
}

pub(crate) fn get_parameters_type_descriptor(desc: &str) -> &str {
  let open = desc.find('(').unwrap();

  let close = desc.find(')').unwrap();

  &desc[open + 1..close]
}

pub(crate) fn parse_parameter_types(params: &str) -> Vec<&str> {
  // Walk the descriptor bytes in place — no intermediate `Vec<char>`
  // allocation. JVM descriptors are ASCII, so byte indices == str indices and
  // every split lands on a char boundary. This runs on the MethodHandle/concat
  // hot path (linkTo* arg marshalling), where the old `chars: Vec<char>`
  // collect was a per-call heap allocation the profiler flagged.
  let bytes = params.as_bytes();
  let mut types = vec![];
  let mut i = 0;

  while i < bytes.len() {
    let start = i;

    match bytes[i] {
      b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => {
        types.push(&params[i..=i]);
        i += 1;
      }
      b'L' => {
        // Object type: Ljava/lang/String;
        i += 1;
        while i < bytes.len() && bytes[i] != b';' {
          i += 1;
        }
        i += 1; // include ;
        types.push(&params[start..i]);
      }
      b'[' => {
        // Array: any number of '[' followed by an element type.
        while i < bytes.len() && bytes[i] == b'[' {
          i += 1;
        }
        if i < bytes.len() && bytes[i] == b'L' {
          i += 1;
          while i < bytes.len() && bytes[i] != b';' {
            i += 1;
          }
          i += 1;
        } else {
          i += 1;
        }
        types.push(&params[start..i]);
      }
      _ => break,
    }
  }

  types
}

pub(crate) fn descriptor_to_classname(desc: &str) -> String {
  match desc {
    d if d.starts_with('L') && d.ends_with(';') => d[1..d.len() - 1].to_string(),
    _ => desc.to_string(),
  }
}

pub(crate) fn get_array_element_class_name(desc: &str) -> String {
  match desc {
    d if d.starts_with('[') => d[1..d.len()].to_string(),
    _ => desc.to_string(),
  }
}

pub(crate) fn classname_to_descriptor(classname: &str) -> String {
  if classname.starts_with("[") {
    return classname.to_owned();
  }
  // Already in descriptor form ("Ljava/lang/String;").
  if classname.starts_with('L') && classname.ends_with(';') {
    return classname.to_owned();
  }
  // Single-letter primitive descriptors (I/J/Z/B/S/C/F/D/V) pass through.
  if classname.len() == 1 && PrimitiveType::from_descriptor(classname).is_some() {
    return classname.to_owned();
  }
  // Every other name is a reference type — including default-package classes
  // with no '/' in the name (a bare contains('/') check broke those).
  format!("L{};", classname)
}

pub(crate) fn get_argument_classnames(descriptor: &str) -> Vec<String> {
  let param_str = get_parameters_type_descriptor(descriptor);

  let types = parse_parameter_types(param_str);

  types.into_iter().map(descriptor_to_classname).collect()
}

// Relative internal-form names of all files under a classpath location. Handles
// both a directory (walk the tree) and a jar (read its central directory) — the
// two forms a classpath entry can take, matching the real JVM.
pub(crate) fn get_classnames_in_module(root: &str) -> Vec<String> {
  if root.ends_with(".jar") {
    // Jar entry: enumerate .class names from the archive index.
    return match crate::class_loader::zip::ZipArchive::open(root) {
      Ok(z) => z.class_names(),
      Err(_) => vec![],
    };
  }

  let mut files = vec![];

  for entry in WalkDir::new(root)
    .into_iter()
    .filter_map(|e| e.ok())
    .filter(|e| e.file_type().is_file())
  {
    let path = entry.path();

    let real_path = path.strip_prefix(root).unwrap().to_str().unwrap();

    files.push(real_path.replace(".class", "").to_string());
  }

  files
}

/// Parse `provides` declarations from a module-info.class file.
/// Returns Vec<(service_interface, Vec<impl_classes>)> in slash notation.
pub(crate) fn parse_module_provides(module_path: &str) -> Vec<(String, Vec<String>)> {
  let path = format!("{}/module-info.class", module_path);
  let data = match std::fs::read(&path) {
    Ok(d) => d,
    Err(_) => return vec![],
  };
  if data.len() < 10 { return vec![]; }

  // Parse constant pool to resolve class names
  let cp_count = u16::from_be_bytes([data[8], data[9]]) as usize;
  let mut cp_strings: Vec<String> = vec![String::new(); cp_count];
  let mut cp_classes: Vec<u16> = vec![0; cp_count]; // class_info -> name_index
  let mut i = 10;
  let mut idx = 1;
  while idx < cp_count && i < data.len() {
    let tag = data[i];
    i += 1;
    match tag {
      1 => { // Utf8
        let len = u16::from_be_bytes([data[i], data[i+1]]) as usize;
        i += 2;
        cp_strings[idx] = String::from_utf8_lossy(&data[i..i+len]).to_string();
        i += len;
      }
      7 => { // Class
        cp_classes[idx] = u16::from_be_bytes([data[i], data[i+1]]);
        i += 2;
      }
      3 | 4 => { i += 4; } // Integer, Float
      5 | 6 => { i += 8; idx += 1; } // Long, Double (takes 2 slots)
      8 => { i += 2; } // String
      9..=12 => { i += 4; } // Fieldref, Methodref, InterfaceMethodref, NameAndType
      15 => { i += 3; } // MethodHandle
      16 => { i += 2; } // MethodType
      17 | 18 => { i += 4; } // Dynamic, InvokeDynamic
      19 | 20 => { i += 2; } // Module, Package
      _ => { return vec![]; } // unknown tag
    }
    idx += 1;
  }

  let resolve_class = |ci: u16| -> String {
    let ni = cp_classes[ci as usize];
    cp_strings.get(ni as usize).cloned().unwrap_or_default()
  };

  // Skip: access_flags(2) + this_class(2) + super_class(2) + interfaces_count(2) + interfaces
  let interfaces_count = u16::from_be_bytes([data[i+6], data[i+7]]) as usize;
  i += 8 + interfaces_count * 2;

  // Skip fields
  let fields_count = u16::from_be_bytes([data[i], data[i+1]]) as usize;
  i += 2;
  for _ in 0..fields_count {
    i += 6; // access_flags + name_index + descriptor_index
    let attrs_count = u16::from_be_bytes([data[i], data[i+1]]) as usize;
    i += 2;
    for _ in 0..attrs_count {
      let attr_len = u32::from_be_bytes([data[i+2], data[i+3], data[i+4], data[i+5]]) as usize;
      i += 6 + attr_len;
    }
  }

  // Skip methods
  let methods_count = u16::from_be_bytes([data[i], data[i+1]]) as usize;
  i += 2;
  for _ in 0..methods_count {
    i += 6;
    let attrs_count = u16::from_be_bytes([data[i], data[i+1]]) as usize;
    i += 2;
    for _ in 0..attrs_count {
      let attr_len = u32::from_be_bytes([data[i+2], data[i+3], data[i+4], data[i+5]]) as usize;
      i += 6 + attr_len;
    }
  }

  // Parse class attributes — find "Module" attribute
  let attrs_count = u16::from_be_bytes([data[i], data[i+1]]) as usize;
  i += 2;
  for _ in 0..attrs_count {
    let name_idx = u16::from_be_bytes([data[i], data[i+1]]) as usize;
    let attr_len = u32::from_be_bytes([data[i+2], data[i+3], data[i+4], data[i+5]]) as usize;
    i += 6;
    let attr_name = cp_strings.get(name_idx).map(|s| s.as_str()).unwrap_or("");
    if attr_name == "Module" {
      // Parse Module attribute: skip module_name(2) + flags(2) + version(2)
      let mut j = i + 6;
      // requires
      let req_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
      j += 2;
      j += req_count * 6; // each: module(2) + flags(2) + version(2)
      // exports
      let exp_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
      j += 2;
      for _ in 0..exp_count {
        j += 4; // package(2) + flags(2)
        let to_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
        j += 2 + to_count * 2;
      }
      // opens
      let opens_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
      j += 2;
      for _ in 0..opens_count {
        j += 4;
        let to_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
        j += 2 + to_count * 2;
      }
      // uses
      let uses_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
      j += 2 + uses_count * 2;
      // provides
      let provides_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
      j += 2;
      let mut result = Vec::new();
      for _ in 0..provides_count {
        let service_idx = u16::from_be_bytes([data[j], data[j+1]]);
        j += 2;
        let with_count = u16::from_be_bytes([data[j], data[j+1]]) as usize;
        j += 2;
        let service_name = resolve_class(service_idx);
        let mut impls = Vec::new();
        for _ in 0..with_count {
          let impl_idx = u16::from_be_bytes([data[j], data[j+1]]);
          j += 2;
          impls.push(resolve_class(impl_idx));
        }
        result.push((service_name, impls));
      }
      return result;
    }
    i += attr_len;
  }
  vec![]
}

#[inline]
pub(crate) fn class_to_dotclass(classname: &str) -> String {
  classname.replace("/", ".")
}

#[inline]
pub(crate) fn dotclass_to_class(classname: &str) -> String {
  classname.replace(".", "/")
}

// Primitive type utilities — single source of truth for descriptor/classname/wrapper mappings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimitiveType {
  Int,
  Long,
  Boolean,
  Byte,
  Short,
  Char,
  Float,
  Double,
  Void,
}

impl PrimitiveType {
  pub const ALL: &[Self] = &[
    Self::Char, Self::Boolean, Self::Byte, Self::Short,
    Self::Int, Self::Long, Self::Float, Self::Double, Self::Void,
  ];

  #[inline]
  pub fn from_descriptor(desc: &str) -> Option<Self> {
    match desc {
      "I" => Some(Self::Int),
      "J" => Some(Self::Long),
      "Z" => Some(Self::Boolean),
      "B" => Some(Self::Byte),
      "S" => Some(Self::Short),
      "C" => Some(Self::Char),
      "F" => Some(Self::Float),
      "D" => Some(Self::Double),
      "V" => Some(Self::Void),
      _ => None,
    }
  }

  #[inline]
  pub fn from_name(name: &str) -> Option<Self> {
    match name {
      "int" | "I" => Some(Self::Int),
      "long" | "J" => Some(Self::Long),
      "boolean" | "Z" => Some(Self::Boolean),
      "byte" | "B" => Some(Self::Byte),
      "short" | "S" => Some(Self::Short),
      "char" | "C" => Some(Self::Char),
      "float" | "F" => Some(Self::Float),
      "double" | "D" => Some(Self::Double),
      "void" | "V" => Some(Self::Void),
      _ => None,
    }
  }

  #[inline]
  pub fn descriptor(self) -> &'static str {
    match self {
      Self::Int => "I",
      Self::Long => "J",
      Self::Boolean => "Z",
      Self::Byte => "B",
      Self::Short => "S",
      Self::Char => "C",
      Self::Float => "F",
      Self::Double => "D",
      Self::Void => "V",
    }
  }

  pub fn java_name(self) -> &'static str {
    match self {
      Self::Int => "int",
      Self::Long => "long",
      Self::Boolean => "boolean",
      Self::Byte => "byte",
      Self::Short => "short",
      Self::Char => "char",
      Self::Float => "float",
      Self::Double => "double",
      Self::Void => "void",
    }
  }

  #[inline]
  pub fn name(self) -> &'static str {
    match self {
      Self::Int => "int",
      Self::Long => "long",
      Self::Boolean => "boolean",
      Self::Byte => "byte",
      Self::Short => "short",
      Self::Char => "char",
      Self::Float => "float",
      Self::Double => "double",
      Self::Void => "void",
    }
  }

}

/// Zero-allocation descriptor scan: returns (param_count, expanded_stack_slots).
/// param_count = number of logical parameters
/// expanded_stack_slots = total stack slots (long/double count as 2)
#[inline(always)]
pub fn descriptor_param_layout(descriptor: &str) -> (usize, usize) {
    let b = descriptor.as_bytes();
    let mut param_count = 0usize;
    let mut stack_slots = 0usize;
    let mut i = 1; // skip '('
    while i < b.len() && b[i] != b')' {
        param_count += 1;
        match b[i] {
            b'J' | b'D' => { stack_slots += 2; i += 1; }
            b'L' => { stack_slots += 1; while i < b.len() && b[i] != b';' { i += 1; } i += 1; }
            b'[' => {
                stack_slots += 1;
                while i < b.len() && b[i] == b'[' { i += 1; }
                if i < b.len() && b[i] == b'L' {
                    while i < b.len() && b[i] != b';' { i += 1; }
                    i += 1;
                } else {
                    i += 1;
                }
            }
            _ => { stack_slots += 1; i += 1; }
        }
    }
    (param_count, stack_slots)
}

/// Calls callback for each parameter: true = cat2 (J/D), false = cat1.
/// Zero allocation.
#[inline(always)]
pub fn for_each_param_cat2(descriptor: &str, mut f: impl FnMut(bool)) {
    let b = descriptor.as_bytes();
    let mut i = 1;
    while i < b.len() && b[i] != b')' {
        let is_cat2 = b[i] == b'J' || b[i] == b'D';
        f(is_cat2);
        match b[i] {
            b'J' | b'D' => { i += 1; }
            b'L' => { while i < b.len() && b[i] != b';' { i += 1; } i += 1; }
            b'[' => {
                while i < b.len() && b[i] == b'[' { i += 1; }
                if i < b.len() && b[i] == b'L' {
                    while i < b.len() && b[i] != b';' { i += 1; }
                    i += 1;
                } else {
                    i += 1;
                }
            }
            _ => { i += 1; }
        }
    }
}

/// Calls callback for each parameter with `is_ref` = true iff it is a reference
/// type (`L...;` or `[...`), false for a primitive (BCDFIJSZ). Zero allocation.
/// Used to root ONLY the reference args across a GC-capable call (a moving GC
/// must never follow a primitive/cat-2 value that happens to look like a pointer).
#[inline(always)]
pub fn for_each_param_ref(descriptor: &str, mut f: impl FnMut(bool)) {
    let b = descriptor.as_bytes();
    let mut i = 1;
    while i < b.len() && b[i] != b')' {
        let is_ref = b[i] == b'L' || b[i] == b'[';
        f(is_ref);
        match b[i] {
            b'J' | b'D' => { i += 1; }
            b'L' => { while i < b.len() && b[i] != b';' { i += 1; } i += 1; }
            b'[' => {
                while i < b.len() && b[i] == b'[' { i += 1; }
                if i < b.len() && b[i] == b'L' {
                    while i < b.len() && b[i] != b';' { i += 1; }
                    i += 1;
                } else {
                    i += 1;
                }
            }
            _ => { i += 1; }
        }
    }
}

/// Raw operand-stack slot count of a descriptor's parameters (cat-2 = 2 slots),
/// EXCLUDING the return type. Equals HotSpot's `size_of_parameters()` for the
/// arg block (sans receiver). Zero allocation.
#[inline(always)]
pub fn total_param_slots(descriptor: &str) -> usize {
    descriptor_param_layout(descriptor).1
}

