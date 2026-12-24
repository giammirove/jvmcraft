use crate::runtime::arguments::{arguments, java_home, modules};
use crate::{
  runtime::{errors, jvm::*, types},
  utils::{descriptor_to_classname, get_argument_classnames, ju4},
};
use crate::runtime::compressed_oops::NarrowOop;
use color_eyre::eyre::{eyre, Result};
use log::{debug, warn};
use std::ffi::CString;
use std::{
  os::{
    fd::RawFd,
    unix::fs::MetadataExt,
  },
  path::Path,
};

impl JavaThread {
  pub(crate) fn exec_native_platform_properties(&mut self) -> Result<types::Slot> {
    // SystemProps$Raw.platformProperties() returns a String[FIXED_LENGTH]
    // indexed by the Raw._*_NDX constants. In OpenJDK the native side
    // (SystemProps.c) is compiled against the javah header generated from the
    // same Raw class, so the length always matches the class library in use.
    // Read FIXED_LENGTH from the loaded class for the same guarantee — the
    // layout differs between releases (JDK 25 added stdin.encoding: 39 → 40).
    let fixed_length = vm!(self, class_loader)
      .get_static_field("jdk/internal/util/SystemProps$Raw", "FIXED_LENGTH")?
      .as_int() as usize;
    let array = vm!(self, heap)
      .alloc_array("java/lang/String", vec![], fixed_length)?;

    Ok(types::Slot::obj_ref(array))
  }

  pub(crate) fn exec_native_vm_properties(&mut self) -> Result<types::Slot> {
    warn!("Assuming Linux when creating VM properties");
    // see  `java -XshowSettings:properties -version`

    // TODO: fixed some values now
    let java_home = java_home();
    let (user_name, user_home) = user_name_and_home();
    let user_dir = std::env::current_dir().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
    let class_path = vm!(self, class_path).get().map_or("", |path| path);
    // os::init_system_properties_values
    let java_library = match std::env::var("LD_LIBRARY_PATH") {
      Ok(path) => format!("{path}:{DEFAULT_LIBRARY_PATH}"),
      Err(_) => DEFAULT_LIBRARY_PATH.to_owned(),
    };

    let sun_boot_library = format!("{}/lib", java_home);

    // HotSpot os::get_OS_name/arch (java_props_md.c): os.name/os.arch reflect
    // the REAL platform. Hardcoded Mac defaults made JNA/oshi on a Linux host
    // try to load darwin-aarch64/libjnidispatch.so (UnsatisfiedLinkError at
    // Minecraft boot).
    #[cfg(target_os = "macos")]
    let default_os_name = "Mac OS X";
    #[cfg(target_os = "linux")]
    let default_os_name = "Linux";
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let default_os_name = std::env::consts::OS;
    #[cfg(target_arch = "aarch64")]
    let default_os_arch = "aarch64";
    #[cfg(target_arch = "x86_64")]
    let default_os_arch = "amd64"; // Java spells x86_64 "amd64" (os.arch)
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let default_os_arch = std::env::consts::ARCH;
    let os_name = default_os_name;
    let os_arch = default_os_arch;
    let os_version = os_release();

    let vm_spec_version = jdk_feature_version(&jdk_runtime_version(java_home)?).to_string();
    let kv = vec![
      // VM / vendor identity — HotSpot populates this whole family from
      // Abstract_VM_Version at boot (see -XshowSettings:properties on the
      // reference JDK). Omitting them isn't harmless: java.vm.name in
      // particular is read unconditionally by com.sun.jna.Platform.<clinit>
      // on Linux (`System.getProperty("java.vm.name").toLowerCase()`), so a
      // null there NPEs JNA → oshi → Minecraft's hardware probe.
      // The name is as HotSpot's, with ours for HOTSPOT_VM_DISTRO.
      ("java.vm.name", "JVMCraft 64-Bit Server VM"),
      ("java.vm.vendor", "JVMCraft"),
      ("java.vm.version", env!("CARGO_PKG_VERSION")),
      ("java.vm.info", arguments().vm_info()),
      ("java.vm.specification.name", "Java Virtual Machine Specification"),
      ("java.vm.specification.vendor", "Oracle Corporation"),
      ("java.vm.specification.version", &vm_spec_version),
      // java.version / java.runtime.* / java.specification.* / java.class.version
      // / java.vendor* are NOT VM properties: VersionProps.init (Java code in
      // the class library) puts them during initPhase1, as in HotSpot.
      ("java.home", java_home),
      ("java.class.path", class_path),
      ("user.home", &user_home),
      ("user.dir", &user_dir),
      ("java.library.path", &java_library),
      ("user.name", &user_name),
      ("java.io.tmpdir", "/tmp"),
      ("native.encoding", "UTF-8"),
      ("file.encoding", "UTF-8"),
      ("os.name", os_name),
      ("os.arch", os_arch),
      ("os.version", &os_version),
      ("file.separator", "/"),
      ("path.separator", ":"),
      ("line.separator", "\n"),
      ("sun.boot.library.path", &sun_boot_library),
      ("sun.cpu.endian", "little"),
      ("sun.arch.data.model", "64"),
      ("sun.jnu.encoding", "UTF-8"),
      ("jdk.image.map.all", "true"),
    ];

    let mut strings: Vec<types::Slot> = vec![];

    // Those of the command line last: they replace the others.
    let command_line = arguments().properties.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    for (k, v) in kv.into_iter().chain(command_line) {
      let key = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), k)?;

      let value = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), v)?;

      strings.push(types::Slot::obj_ref(key));

      strings.push(types::Slot::obj_ref(value));
    }

    let strings_len = strings.len();

    let array = vm!(self, heap)
      .alloc_array("java/lang/String", strings, strings_len)?;

    Ok(types::Slot::obj_ref(array))
  }

  pub(crate) fn exec_native_hash_code(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class = args.recv();

    let obj_ref = class.as_ref();
    if obj_ref == 0 {
      return Err(eyre!("hashCode called on null"));
    }
    let hash_code = vm!(self, heap).obj_hash(obj_ref);
    Ok(types::Slot::int(hash_code as i32))
  }

  // public final native Class<?> getClass();
  pub(crate) fn exec_native_get_class(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let obj_ref = args.recv().as_ref();
    if obj_ref == 0 {
      return Err(eyre!(self.alloc_exception("java/lang/NullPointerException")));
    }
    // JVM_GetClass: obj->klass()->java_mirror().
    let klass = vm!(self, heap).oop(obj_ref).klass;
    let klass = klass.get().ok_or_else(|| eyre!("getClass: object {:#x} has no klass", obj_ref))?;
    Ok(types::Slot::obj_ref(self.mirror_of(klass)?))
  }

  // public static native void arraycopy(Object src, int srcPos, Object dest, int destPos, int
  // length)
  /// System.arraycopy (HotSpot JVM_ArrayCopy → Klass::copy_array:
  /// TypeArrayKlass::copy_array / ObjArrayKlass::copy_array + do_copy).
  pub(crate) fn exec_native_arraycopy(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let (src, src_pos) = (args.params[0].as_ref(), args.params[1].as_int());
    let (dst, dst_pos, length) = (args.params[2].as_ref(), args.params[3].as_int(), args.params[4].as_int());
    if src == 0 || dst == 0 {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(types::Slot::NONE);
    }
    if crate::runtime::arraycopy::generic_arraycopy(self, src, src_pos, dst, dst_pos, length) != 0 { return Ok(types::Slot::NONE); }
    let sk = vm!(self, heap).obj_klass(src);
    let dk = vm!(self, heap).obj_klass(dst);
    if sk.is_null() || dk.is_null() {
      return Err(eyre!("arraycopy: src {:#x} or dst {:#x} has no klass", src, dst));
    }
    // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
    let (s, d) = unsafe { (&*sk, &*dk) };
    // Klass::copy_array on a non-array source.
    if !s.is_array_klass {
      return self.arraycopy_throw("java/lang/ArrayStoreException",
        format!("arraycopy: source type {} is not an array", external_name(s.get_name())));
    }
    let s_ref = s.array_element_is_ref;
    // Destination type check (TypeArrayKlass / ObjArrayKlass::copy_array).
    if !d.is_array_klass {
      return self.arraycopy_throw("java/lang/ArrayStoreException",
        format!("arraycopy: destination type {} is not an array", external_name(d.get_name())));
    }
    if s_ref != d.array_element_is_ref {
      let msg = if s_ref {
        format!("arraycopy: type mismatch: can not copy object array[] into {}[]", type_name(d))
      } else {
        format!("arraycopy: type mismatch: can not copy {}[] into object array[]", type_name(s))
      };
      return self.arraycopy_throw("java/lang/ArrayStoreException", msg);
    }
    if s.array_elem != d.array_elem {
      return self.arraycopy_throw("java/lang/ArrayStoreException",
        format!("arraycopy: type mismatch: can not copy {}[] into {}[]", type_name(s), type_name(d)));
    }
    let what = |k: &crate::class_loader::class_file::ClassFile| -> String {
      if s_ref { "object array".to_owned() } else { type_name(k).to_owned() }
    };
    let s_len = vm!(self, heap).oop(src).len;
    let d_len = vm!(self, heap).oop(dst).len;
    // Offsets and lengths non-negative, then the ranges.
    if src_pos < 0 || dst_pos < 0 || length < 0 {
      let msg = if src_pos < 0 {
        format!("arraycopy: source index {} out of bounds for {}[{}]", src_pos, what(s), s_len)
      } else if dst_pos < 0 {
        format!("arraycopy: destination index {} out of bounds for {}[{}]", dst_pos, what(d), d_len)
      } else {
        format!("arraycopy: length {} is negative", length)
      };
      return self.arraycopy_throw("java/lang/ArrayIndexOutOfBoundsException", msg);
    }
    let (len_u, sp_u, dp_u) = (length as u32, src_pos as u32, dst_pos as u32);
    if len_u.wrapping_add(sp_u) > s_len || len_u.wrapping_add(dp_u) > d_len {
      let msg = if len_u.wrapping_add(sp_u) > s_len {
        format!("arraycopy: last source index {} out of bounds for {}[{}]", len_u.wrapping_add(sp_u), what(s), s_len)
      } else {
        format!("arraycopy: last destination index {} out of bounds for {}[{}]", len_u.wrapping_add(dp_u), what(d), d_len)
      };
      return self.arraycopy_throw("java/lang/ArrayIndexOutOfBoundsException", msg);
    }
    if length == 0 {
      return Ok(types::Slot::NONE);
    }
    let n = length as usize;
    // Arrays of references of different classes: the others are done.
    let from = unsafe { (types::Oop::elements(src, types::ElemType::Ref) as *const NarrowOop).add(src_pos as usize) };
    let to = unsafe { (types::Oop::elements(dst, types::ElemType::Ref) as *mut NarrowOop).add(dst_pos as usize) };
    // ObjArrayKlass::do_copy: when the source element klass is a subtype of
    // the destination's, no per-element check is needed.
    let bound = vm_mut!(self, class_loader).array_element_klass(d)?;
    let stype = vm_mut!(self, class_loader).array_element_klass(s)?;
    if self.klass_is_subtype_of(stype, bound)? {
      unsafe { std::ptr::copy_nonoverlapping(from, to, n); }
      crate::runtime::cardtable::mark_range(to, n);
      return Ok(types::Slot::NONE);
    }
    // Checkcast copy: elements are stored until the first that does not
    // conform to the destination element klass.
    for i in 0..n {
      let v = unsafe { *from.add(i) };
      if !v.is_null() {
        let vk = vm!(self, heap).obj_klass(v.as_ref());
        if vk.is_null() || !self.klass_is_subtype_of(vk, bound)? {
          // SAFETY: element klasses are Box-pinned ClassFiles.
          let (st, bd) = unsafe { (&*stype, &*bound) };
          let msg = if !self.klass_is_subtype_of(bound, stype)? {
            format!("arraycopy: type mismatch: can not copy {}[] into {}[]",
              external_name(st.get_name()), external_name(bd.get_name()))
          } else {
            format!("arraycopy: element type mismatch: can not cast one of the elements of {}[] to the type of the destination array, {}",
              external_name(st.get_name()), external_name(bd.get_name()))
          };
          return self.arraycopy_throw("java/lang/ArrayStoreException", msg);
        }
      }
      unsafe { *to.add(i) = v; }
      crate::runtime::cardtable::mark(unsafe { to.add(i) });
    }
    Ok(types::Slot::NONE)
  }

  fn arraycopy_throw(&mut self, exc: &str, msg: String) -> Result<types::Slot> {
    self.pending_exception = Some(self.alloc_exception_msg(exc, &msg).0);
    Ok(types::Slot::NONE)
  }

  /// Reflection::array_get after jvm.cpp check_array: the element and its type,
  /// or None if an exception was set.
  pub(crate) fn array_reflect_get(&mut self, arr_ref: ju4, index: i32, primitive_only: bool)
    -> Result<Option<(types::Slot, types::ElemType)>> {
    if arr_ref == 0 {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(None);
    }
    let not_an_array = match vm!(self, heap).get_array_view(arr_ref) {
      Err(_) => "Argument is not an array",
      Ok(a) if primitive_only && a.elem_type() == types::ElemType::Ref => "Argument is not an array of primitive type",
      Ok(a) => {
        // A negative index is out of bounds too.
        if index as u32 as usize >= a.len() {
          self.pending_exception = Some(self.alloc_exception("java/lang/ArrayIndexOutOfBoundsException").0);
          return Ok(None);
        }
        return Ok(Some((a.get(index as usize)?, a.elem_type())));
      }
    };
    self.pending_exception = Some(self.alloc_exception_msg("java/lang/IllegalArgumentException", not_an_array).0);
    Ok(None)
  }

  /// JVM_GetPrimitiveArrayElement: the element widened to `to`.
  pub(crate) fn array_reflect_get_prim(&mut self, arr_ref: ju4, index: i32, to: types::ElemType) -> Result<types::Slot> {
    let Some((value, from)) = self.array_reflect_get(arr_ref, index, true)? else { return Ok(types::Slot::NONE) };
    if let Some(v) = types::widen(value, from, to) { return Ok(v); }
    self.pending_exception = Some(self.alloc_exception_msg(
      "java/lang/IllegalArgumentException", "argument type mismatch").0);
    Ok(types::Slot::NONE)
  }

  /// Common validation for java.lang.reflect.Array setters: null/non-array →
  /// IllegalArgumentException, out-of-range index → ArrayIndexOutOfBoundsException.
  /// Returns the element classname on success, or None if an exception was set.
  fn array_reflect_check(&mut self, arr_ref: ju4, index: i32) -> Result<Option<String>> {
    if arr_ref == 0 {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalArgumentException", "Argument is not an array").0);
      return Ok(None);
    }
    let arr = match vm!(self, heap).get_array_view(arr_ref) {
      Ok(a) => a,
      Err(_) => {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/IllegalArgumentException", "Argument is not an array").0);
        return Ok(None);
      }
    };
    if index < 0 || index as usize >= arr.len() {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/ArrayIndexOutOfBoundsException",
        &format!("Index {} out of bounds for length {}", index, arr.len())).0);
      return Ok(None);
    }
    Ok(Some(arr.get_element_classname().to_owned()))
  }

  /// Widen an int/long/float/double `prim` slot into the array's primitive
  /// `elem` type, following JLS widening (HotSpot Reflection::array_set). Returns
  /// None (and sets IllegalArgumentException) if `elem` is not a primitive the
  /// source widens to.
  fn widen_prim(&mut self, elem: &str, prim: types::Slot, src: char) -> Option<types::Slot> {
    // src: 'I' (covers boolean/byte/char/short/int promoted to int), 'J', 'F', 'D'.
    // `elem` may be a full name ("int") or descriptor letter ("I") depending on
    // how the array klass names its component — normalize to the letter.
    let dest = match crate::utils::PrimitiveType::from_name(elem) {
      Some(p) => p.descriptor(),  // "I","J","Z","B","S","C","F","D"
      None => return { self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalArgumentException", "argument type mismatch").0); None },
    };
    let as_i = prim.as_int();
    let r = match (dest, src) {
      ("Z", 'I') => Some(types::Slot::int(as_i & 1)),
      ("B", 'I') => Some(types::Slot::int(as_i as i8 as i32)),
      ("C", 'I') => Some(types::Slot::int(as_i & 0xFFFF)),
      ("S", 'I') => Some(types::Slot::int(as_i as i16 as i32)),
      ("I", 'I') => Some(types::Slot::int(as_i)),
      ("J", 'I') => Some(types::Slot::long(as_i as i64)),
      ("J", 'J') => Some(types::Slot::long(prim.as_long())),
      ("F", 'I') => Some(types::Slot::float(as_i as f32)),
      ("F", 'J') => Some(types::Slot::float(prim.as_long() as f32)),
      ("F", 'F') => Some(types::Slot::float(prim.as_float())),
      ("D", 'I') => Some(types::Slot::double(as_i as f64)),
      ("D", 'J') => Some(types::Slot::double(prim.as_long() as f64)),
      ("D", 'F') => Some(types::Slot::double(prim.as_float() as f64)),
      ("D", 'D') => Some(types::Slot::double(prim.as_double())),
      _ => None,
    };
    if r.is_none() {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalArgumentException", "argument type mismatch").0);
    }
    r
  }

  /// java.lang.reflect.Array.set: store a (possibly boxed) value into an array,
  /// unboxing + widening for primitive arrays; reference arrays store the ref.
  pub(crate) fn array_reflect_set(&mut self, arr_ref: ju4, index: i32, value: types::Slot) -> Result<()> {
    let elem = match self.array_reflect_check(arr_ref, index)? { Some(e) => e, None => return Ok(()) };
    let is_prim = crate::runtime::types::is_primitive(&elem);
    if !is_prim {
      // Reference array: null always allowed; otherwise the value's class must
      // be assignable to the element type (Reflection.array_set throws
      // IllegalArgumentException — NOT ArrayStoreException — on a bad type).
      if value.as_ref() != 0 {
        let vcls = vm!(self, heap).classname_of(value.as_ref()).to_owned();
        if !crate::runtime::types::check_type(vm_mut!(self, class_loader), &elem, &vcls).unwrap_or(false) {
          self.pending_exception = Some(self.alloc_exception_msg(
            "java/lang/IllegalArgumentException", "argument type mismatch").0);
          return Ok(());
        }
      }
      vm!(self, heap).get_array_view(arr_ref)?.set(index as usize, value)?;
      return Ok(());
    }
    // Primitive array: value must be the matching wrapper; unbox then widen.
    if value.as_ref() == 0 {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalArgumentException", "argument type mismatch").0);
      return Ok(());
    }
    let wrapper = vm!(self, heap).get_obj_view(value.as_ref())?.get_classname().to_owned();
    let (unboxed, src) = match wrapper.as_str() {
      "java/lang/Boolean"   => (types::Slot::int(vm!(self, heap).get_obj_view(value.as_ref())?.get_field("value")?.as_int()), 'I'),
      "java/lang/Byte"      => (self.unbox_if_needed(value)?, 'I'),
      "java/lang/Character" => (self.unbox_if_needed(value)?, 'I'),
      "java/lang/Short"     => (self.unbox_if_needed(value)?, 'I'),
      "java/lang/Integer"   => (self.unbox_if_needed(value)?, 'I'),
      "java/lang/Long"      => (self.unbox_if_needed(value)?, 'J'),
      "java/lang/Float"     => (self.unbox_if_needed(value)?, 'F'),
      "java/lang/Double"    => (self.unbox_if_needed(value)?, 'D'),
      _ => {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/IllegalArgumentException", "argument type mismatch").0);
        return Ok(());
      }
    };
    // boolean only accepts Boolean; the widen table rejects other src→boolean.
    if let Some(w) = self.widen_prim(&elem, unboxed, src) {
      vm!(self, heap).get_array_view(arr_ref)?.set(index as usize, w)?;
    }
    Ok(())
  }

  /// java.lang.reflect.Array.setInt/setLong/... : store a primitive with
  /// widening. `src` is the source primitive kind ('I' for boolean/byte/char/
  /// short/int, 'J' long, 'F' float, 'D' double) — the caller knows it from the
  /// setter signature (Slot is an untyped word, so it can't be inferred).
  pub(crate) fn array_reflect_set_prim(&mut self, arr_ref: ju4, index: i32, prim: types::Slot, src: char) -> Result<()> {
    let elem = match self.array_reflect_check(arr_ref, index)? { Some(e) => e, None => return Ok(()) };
    if !crate::runtime::types::is_primitive(&elem) {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalArgumentException", "argument type mismatch").0);
      return Ok(());
    }
    if let Some(w) = self.widen_prim(&elem, prim, src) {
      vm!(self, heap).get_array_view(arr_ref)?.set(index as usize, w)?;
    }
    Ok(())
  }

  // public static native int floatToRawIntBits(float value);
  pub(crate) fn exec_native_float_to_raw_int_bits(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let value = args.params[0].as_float();

    let bits: i32 = f32::to_bits(value) as i32;

    Ok(types::Slot::int(bits))
  }

  // public static native int floatToIntBits(float value);
  pub(crate) fn exec_native_float_to_int_bits(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let value = args.params[0].as_float();

    let bits = if value.is_nan() {
      0x7fc00000 // Canonical NaN
    } else {
      value.to_bits()
    };

    Ok(types::Slot::int(bits as i32))
  }

  // public static native long doubleToRawLongBits(double value);
  pub(crate) fn exec_native_double_to_raw_long_bits(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let value = args.params[0].as_double();

    let bits: u64 = value.to_bits(); // equivalent to doubleToRawLongBits
    Ok(types::Slot::long(bits as i64))
  }

  // public static native long doubleToLongBits(double value);
  pub(crate) fn exec_native_double_to_long_bits(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let value = args.params[0].as_double();

    let bits = if value.is_nan() {
      0x7ff8000000000000 // canonical NaN
    } else {
      value.to_bits()
    };

    Ok(types::Slot::long(bits as i64))
  }

  // private native Throwable fillInStackTrace(int dummy);
  pub(crate) fn exec_native_fill_in_stack_trace(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // Throwable.fillInStackTrace(int): the int arg is unused by HotSpot.
    let throwable_slot = args.recv();
    let throwable_ref = throwable_slot.as_ref();
    self.populate_backtrace(throwable_ref);
    Ok(throwable_slot)
  }

  // public static native void initialize();
  pub(crate) fn exec_native_initialize(&mut self) -> Result<types::Slot> {
    warn!("Initialize NOT IMPLEMENTED YET");

    Ok(types::Slot::NONE)
  }

  // public static native int getCDSConfigStatus();
  // 0 - disabled , 1 - enabled and supported, 2+ - reserved
  pub(crate) fn exec_native_get_cds_config_status(&mut self) -> Result<types::Slot> {
    Ok(types::Slot::int(0))
  }

  // public static native void initializeFromArchive(Class<?> klass);
  pub(crate) fn exec_native_initialize_from_archive(&mut self) -> Result<types::Slot> {
    warn!("INITIALIZE FROM ARCHIVE NOT IMPLEMENTED YET");

    Ok(types::Slot::NONE)
  }

  // public static native long getRandomSeedForDumping();
  pub(crate) fn exec_native_get_random_seed_for_dumping(&mut self) -> Result<types::Slot> {
    let seed = rand::random::<u64>();

    Ok(types::Slot::long(seed as i64))
  }

  pub(crate) fn exec_native_get_next_thread_id_offset(&mut self) -> Result<types::Slot> {
    // HotSpot JVM_GetNextThreadIdOffset → ThreadIdentifier::unsafe_offset():
    // the ABSOLUTE address of the off-heap counter, which Thread$ThreadIdentifiers
    // bumps with Unsafe.getAndAddLong(null, addr, 1). SharedJVM lives in an Arc
    // for the VM's lifetime, so the address is stable.
    let counter: &std::sync::atomic::AtomicI64 = vm!(self, next_thread_id);
    let addr = counter.as_ptr() as i64;

    Ok(types::Slot::long(addr))
  }

  // private static native void setIn0(InputStream in);
  pub(crate) fn exec_native_set_in0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let input_stream_ref = args.params[0].as_ref();

    let class = vm!(self, class_loader).get_mut("java/lang/System")?;

    class.put_static_field("in", types::Slot::obj_ref(input_stream_ref))?;

    Ok(types::Slot::NONE)
  }

  // private static native void setOut0(PrintStream out);
  pub(crate) fn exec_native_set_out0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let output_stream_ref = args.params[0].as_ref();

    let class = vm!(self, class_loader).get_mut("java/lang/System")?;

    class.put_static_field("out", types::Slot::obj_ref(output_stream_ref))?;

    Ok(types::Slot::NONE)
  }

  // private static native void setErr0(PrintStream out);
  pub(crate) fn exec_native_set_err0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let err_ref = args.params[0].as_ref();

    let class = vm!(self, class_loader).get_mut("java/lang/System")?;

    class.put_static_field("err", types::Slot::obj_ref(err_ref))?;

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_clone(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let obj_ref = args.recv().as_ref();

    let obj_class_name = vm!(self, heap).classname_of(obj_ref).to_string();

    // JVM_Clone: nor is a java.lang.ref.Reference.
    // SAFETY: the class of an object.
    let klass = unsafe { &*vm!(self, heap).obj_klass(obj_ref) };
    if klass.field_layout().reference.is_some() || !vm!(self, class_loader).is_cloneable(&obj_class_name)? {
      self.pending_exception = Some(self.alloc_exception_msg("java/lang/CloneNotSupportedException", &obj_class_name).0); return Ok(types::Slot::NONE);
    }

    // Allocate new object and copy fields
    let cloned_ref = vm!(self, heap).clone_instance(obj_ref)?;
    if klass.has_finalizer() { return self.register_finalizer(cloned_ref); }

    Ok(types::Slot::obj_ref(cloned_ref))
  }

  pub(crate) fn exec_native_find_signal0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let signal_str = self.java_string_value(args.params[0].as_ref())?;

    let signal_num = match signal_str.as_str() {
      "HUP" => 1,
      "INT" => 2,
      "QUIT" => 3,
      "ILL" => 4,
      "ABRT" => 6,
      "FPE" => 8,
      "KILL" => 9,
      "SEGV" => 11,
      "PIPE" => 13,
      "ALRM" => 14,
      "TERM" => 15,
      _ => -1,
    };

    Ok(types::Slot::int(signal_num))
  }

  pub(crate) fn exec_native_handle0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("Handle0 not implemented yet");

    let _handler_addr = args.params[1].as_long();

    let _sig = args.params[0].as_int();

    // return old signal handler's address -> 0 for now
    Ok(types::Slot::long(0))
  }

  pub(crate) fn exec_native_current_thread(&mut self) -> Result<types::Slot> {
    let thread_obj = self.get_current_thread_obj();

    Ok(thread_obj)
  }

  pub(crate) fn exec_native_process_environment_environ(&mut self) -> Result<types::Slot> {
    // ProcessEnvironment_md.c: a byte[][] with names and values in turn.
    extern "C" { static environ: *const *const std::ffi::c_char; }
    let mut entries: Vec<types::Slot> = vec![];
    // SAFETY: a null-terminated array of C strings, which nothing changes once
    // Java code runs.
    let mut at = unsafe { environ };
    while !at.is_null() && !unsafe { *at }.is_null() {
      let variable = unsafe { std::ffi::CStr::from_ptr(*at) }.to_bytes();
      // Ignore corrupted environment variables.
      if let Some(end) = variable.iter().position(|&b| b == b'=') {
        for bytes in [&variable[..end], &variable[end + 1..]] {
          entries.push(types::Slot::obj_ref(vm!(self, heap).alloc_byte_array(bytes)));
        }
      }
      at = unsafe { at.add(1) };
    }
    let len = entries.len();
    let result = vm!(self, heap).alloc_array("[B", entries, len)?;
    Ok(types::Slot::obj_ref(result))
  }

  pub(crate) fn exec_native_get_current_carrier_thread(&mut self) -> Result<types::Slot> {
    // TODO:
    warn!("Carrier Thread is Virtual Thread for now");

    let thread_obj = self.get_current_thread_obj();

    Ok(thread_obj)
  }

  pub(crate) fn exec_native_get_stack_access_control_context(
    &mut self,
  ) -> Result<types::Slot> {
    warn!("Empty domain in get stack access control context");

    // Return NULL meaning everything is privileged
    Ok(types::Slot::NULL)

    // Create an AccessControlContext object
    //let acc_ref = self
    //    .heap
    //    .alloc_obj(&mut self.classes, "java/security/AccessControlContext")?
    //    .as_ref()?;
    //
    //let array_ref = self
    //    .heap
    //    .alloc_array("java/security/ProtectionDomain", vec![], 0)?
    //    .as_ref()?;
    //
    //let acc_obj = vm!(self, heap).get_obj_view(acc_ref)?;
    //acc_obj.put_field("context", types::Slot::obj_ref(array_ref))?;
    //
    //self.push_stack(types::Slot::obj_ref(acc_ref))?;
    //Ok(None)
  }

  pub(crate) fn exec_native_set_priority0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // In real JVM, setPriority0 sets the OS-level thread priority.
    // Java-visible priority lives in Thread$FieldHolder.priority (set by Java code).
    // We just consume the arg and no-op (single-threaded).
    let _priority = args.params[0].as_int();
    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_start0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let thread_ref = args.recv().as_ref();

    let thread_obj = vm!(self, heap).get_obj_view(thread_ref)?;
    let class_name = thread_obj.get_classname().to_string();

    // Resolve the run method — read the declaring class through the Method*.
    let run_mptr = vm!(self, class_loader)
      .resolve_method_ptr(&class_name, "run", "()V", true)
      .ok_or_else(|| eyre!("MethodNotFound: {}.run()V", class_name))?;
    let run_class: String = {
      let h = unsafe { &*run_mptr }.holder();
      if h.is_null() { class_name.to_string() } else { unsafe { &*h }.get_name().to_string() }
    };

    // Per-JVM flag (initialized from env JVMCRAFT_THREADS): suppress spawning
    // for tests that don't need real threads. Per-JVM (not env) so one test
    // setting it doesn't leak into other tests in the same process.
    if !vm!(self, threads_enabled).load(std::sync::atomic::Ordering::Relaxed) {
      return Ok(types::Slot::NONE);
    }
    // Blocked, for a collection, until its closure runs: that of a deferred thread only does
    // after bootstrap.
    let mut new_thread = crate::runtime::jvm::RegisteredThread::register(&self.vm, thread_ref);
    // Thread.isAlive()
    new_thread.set_eetop(1)?;

    // Push Thread.run() as the initial frame
    if let Err(e) = new_thread.push_frame_from_class(
      &run_class, "run", "()V",
      &[types::Slot::obj_ref(thread_ref)],
    ) {
      log::warn!("[THREAD] Failed to push run frame for {}: {}", class_name, e);
      return Ok(types::Slot::NONE);
    }

    // Daemon flag (Thread.holder.daemon in JDK 23). HotSpot's DestroyJavaVM
    // waits only for NON-daemon threads to finish; daemon threads (Reference
    // Handler, Common-Cleaner, Finalizer) are abandoned at VM exit. We mirror
    // that by only registering a JoinHandle (which join_all waits on) for
    // non-daemon threads. Read before the spawn closure moves new_thread; the
    // daemon field is finalized by the time start0 runs.
    let is_daemon = (|| -> Option<bool> {
      let obj = vm!(self, heap).get_obj_view(thread_ref).ok()?;
      let holder_ref = obj.get_field("holder").ok()?.as_ref();
      if holder_ref == 0 { return None; }
      let holder = vm!(self, heap).get_obj_view(holder_ref).ok()?;
      Some(holder.get_field("daemon").ok()?.as_int() != 0)
    })().unwrap_or(false);

    // HotSpot os::create_thread (os_bsd.cpp): the PARENT blocks on a monitor
    // until the child signals INITIALIZED from thread_native_entry — "Wait
    // until child thread is either initialized or aborted". This handshake is
    // what guarantees the child OS thread is up and runnable when start0
    // returns. Without it an interpreted caller can reach
    // ForkJoinTask.join → tryRemoveAndExec before the just-created FJ worker
    // even enters its run loop, stealing the task back and executing it on
    // the WRONG thread (main instead of ForkJoinWorkerThread) — which breaks
    // inForkJoinPool(), makes nested fork() target the common pool instead of
    // the owning pool, and stalls helpQuiesce (the TCK "ForkJoin common pool
    // thread stuck" cluster).
    let started = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let started_child = started.clone();

    // Thread::start: RUNNABLE before the thread runs, not after ("we do not
    // know the exact thread state at that time").
    new_thread.set_thread_status(crate::native::native_dispatcher::java_thread_status::RUNNABLE);

    let spawn_fn = move || {
      if new_thread.sync.is_shutdown() { return; }
      new_thread.unwind_if_shut_down();
      // Signal INITIALIZED (HotSpot thread_native_entry: set_state(INITIALIZED)
      // + sync->notify_all()). Done last, so that the thread is able to run Java
      // the moment the parent resumes.
      {
        let (lock, cvar) = &*started_child;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
      }
      // Now actually running Java. Flip BLOCKED→IN_JAVA via the native→Java
      // barrier (blocks first if a safepoint is already in progress, so we don't
      // start mutating mid-collection).
      new_thread.transition_from_native();
      let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        new_thread.run_frame_dispatch()
      }));
      let result = match result {
        Ok(r) => r,
        Err(_) => Err(color_eyre::eyre::eyre!("thread panic")),
      };
      new_thread.exit(crate::runtime::thread::ExitType::Normal);
      if let Err(e) = result {
        let msg = format!("{}", e);
        if !msg.contains("shutdown") {
          log::warn!("[THREAD] Thread {} exited with error: {}", class_name, msg);
        }
      }
    };

    // Like HotSpot: defer thread spawn until after bootstrap completes.
    // Prevents races on ClassLoader/Heap during class loading.
    //
    // Stack size: HotSpot's interpreter recurses on the native stack for
    // each Java method call, and Minecraft's world-gen pipeline goes deep
    // (Mojang dispatch + LambdaForm + ConcurrentHashMap.computeIfAbsent).
    // macOS's default 8MB thread stack overflows here, manifesting as a
    // CPU-level "Illegal instruction: 4" with no panic message because the
    // overflow corrupts the return address. Use the same 64MB we give the
    // main thread.
    if !vm!(self, bootstrap_complete).load(std::sync::atomic::Ordering::Relaxed) {
      vm!(self, deferred_threads).push((is_daemon, Box::new(spawn_fn)));
    } else {
      // Pull the Java thread's `name` field so progress logs can distinguish
      // which Java thread is running (Server thread vs Worker-Main-N vs ...).
      // Falls back to "unnamed" if name is null or unreadable.
      let java_thread_name = (|| -> Option<String> {
        let obj = vm!(self, heap).get_obj_view(thread_ref).ok()?;
        let name_ref = obj.get_field("name").ok()?.as_ref();
        if name_ref == 0 { return None; }
        vm!(self, heap).get_string(name_ref).ok()
      })();
      // Stack size: 2MB for spawned threads (was 64MB). Most Java threads need
      // <1MB; Minecraft worldgen's deepest dispatch + LambdaForm chains peak ~1.5MB.
      // macOS's kernel serializes on the VM lock for large mmap reservations, so
      // 64MB × many concurrent threads causes massive sys-time overhead (observed:
      // 8-thread jcstress 3.3x slower than single-threaded due to mmap contention).
      // 2MB eliminates the bottleneck while providing ample headroom. The main
      // thread keeps its large stack (set at process launch, not here).
      // HotSpot default: -Xss1m (1MB) for most platforms, tunable via -Xss.
      // 2MB gives ample headroom for deep Minecraft dispatch chains while
      // avoiding the macOS mmap-contention the prior 64MB caused.
      let mut builder = std::thread::Builder::new().stack_size(2 * 1024 * 1024);
      if let Some(n) = java_thread_name { builder = builder.name(n); }
      let handle = builder.spawn(spawn_fn).expect("thread spawn failed");
      // HotSpot os::create_thread: "Wait until child thread is either
      // initialized or aborted" — block until the child signals INITIALIZED.
      // (The child aborts without signalling only if the VM is shutting down;
      // bound the wait so shutdown can't wedge start0.)
      {
        let (lock, cvar) = &*started;
        let mut ready = lock.lock().unwrap();
        while !*ready {
          let (guard, timeout) = cvar
            .wait_timeout(ready, std::time::Duration::from_millis(100))
            .unwrap();
          ready = guard;
          if timeout.timed_out() { break; }
        }
      }
      // Only non-daemon threads keep the VM alive (HotSpot DestroyJavaVM).
      // Daemon handles are dropped (detached): the OS thread runs until the
      // process exits, but join_all never waits on it.
      if is_daemon {
        drop(handle);
      } else {
        vm_direct!(self, thread_registry).add_handle(handle);
      }
    }

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_is_finalization_enabled(&mut self) -> Result<types::Slot> {
    // InstanceKlass::is_finalization_enabled, without --finalization=disabled.
    Ok(types::Slot::int(true as i32))
  }


  pub(crate) fn exec_native_is_array(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // JVM_IsArrayClass: the mirror's klass is an array klass (null for primitives).
    let class_ref = args.recv().as_ref();
    let k = vm!(self, heap).mirror_klass(class_ref)?;
    let is_array = !k.is_null() && unsafe { &*k }.is_array_klass;
    Ok(types::Slot::int(is_array as i32))
  }

  pub(crate) fn exec_set_boot_loader_unnamed_module0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let module_ref = args.params[0].as_ref();

    self.set_boot_loader_unnamed_module(module_ref);

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_map_library_name(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let libname_ref = args.params[0].as_ref();

    let libname_str = vm!(self, heap).get_string(libname_ref)?;

    let mapped = if cfg!(target_os = "windows") {
      format!("{}.dll", libname_str)
    } else if cfg!(target_os = "macos") {
      format!("lib{}.dylib", libname_str)
    } else {
      format!("lib{}.so", libname_str)
    };

    let result_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &mapped)?;

    Ok(types::Slot::obj_ref(result_ref))
  }

  pub(crate) fn exec_native_find_builtin_lib(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("Fixing my path here for JDK-23");

    let libstr = self.java_string_value(args.params[0].as_ref())?;

    let lib_path = format!("{}{}", java_home(), libstr);

    let path = Path::new(&lib_path);

    if path.exists() {
      let result_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &lib_path)?;

      Ok(types::Slot::obj_ref(result_ref))
    } else {
      // fall back to system wise libs
      Ok(types::Slot::NULL)
    }

  }

  pub(crate) fn exec_native_ensure_materialized_for_stack_walk(
    &mut self, args: &crate::native::native_args::NativeArgs,
  ) -> Result<types::Slot> {
    let _obj = args.params[0];
    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_unix_native_dispatcher_init(&mut self) -> Result<types::Slot> {
    warn!("Dispatcher Init is not fully implemented");

    Ok(types::Slot::int(0))
  }

  pub(crate) fn exec_native_getcwd(&mut self) -> Result<types::Slot> {
    let cwd = std::env::current_dir()?.to_string_lossy().into_owned();

    let bytes: Vec<u8> = cwd.into_bytes();

    let array_ref = vm!(self, heap).alloc_array(
      "B",
      bytes.iter().map(|b| types::Slot::int(*b as i8 as i32)).collect(),
      bytes.len(),
    )?;

    Ok(types::Slot::obj_ref(array_ref))
  }

  pub(crate) fn exec_native_identity_hash_code(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let obj_ref = args.params[0].as_ref();

    let hash_code = vm!(self, heap).obj_hash(obj_ref);
    Ok(types::Slot::int(hash_code as i32))
  }

  pub(crate) fn exec_native_stat0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let attr_ref = args.params[1].as_ref();

    let path_ptr = args.params[0].as_long() as u64;

    // 1. Read the null-terminated path string from off-heap memory
    let path = vm!(self, nativememory).read_string(path_ptr)?;

    // 2. Perform stat
    match std::fs::metadata(&path) {
      Ok(meta) => {
        let file_obj = vm!(self, heap).get_obj_view(attr_ref)?;

        // Example: populate fields (names may vary by JDK)
        file_obj.put_field("st_mode", types::Slot::int(meta.mode() as i32))?;

        file_obj.put_field("st_ino", types::Slot::long(meta.ino() as i64))?;

        file_obj.put_field("st_dev", types::Slot::long(meta.dev() as i64))?;

        file_obj.put_field("st_rdev", types::Slot::long(meta.rdev() as i64))?;

        file_obj.put_field("st_nlink", types::Slot::int(meta.nlink() as i32))?;

        file_obj.put_field("st_uid", types::Slot::int(meta.uid() as i32))?;

        file_obj.put_field("st_gid", types::Slot::int(meta.gid() as i32))?;

        file_obj.put_field("st_size", types::Slot::long(meta.size() as i64))?;

        file_obj.put_field("st_atime_sec", types::Slot::long(meta.atime()))?;

        file_obj.put_field("st_atime_nsec", types::Slot::long(meta.atime_nsec()))?;

        file_obj.put_field("st_mtime_sec", types::Slot::long(meta.mtime()))?;

        file_obj.put_field("st_mtime_nsec", types::Slot::long(meta.mtime_nsec()))?;

        file_obj.put_field("st_ctime_sec", types::Slot::long(meta.ctime()))?;

        file_obj.put_field("st_ctime_nsec", types::Slot::long(meta.ctime_nsec()))?;

        Ok(types::Slot::int(0))
      }
      Err(_) => {
        // TODO: Map error to errno if desired
        Ok(types::Slot::int(-1))
      }
    }

  }

  pub(crate) fn exec_native_library_load(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let _throw = args.params[3].as_int();
    let _is_built_in = args.params[2].as_int();
    let path_ref = args.params[1].as_ref();
    // JNI_OnLoad runs Java code.
    let lib_ref = self.gc_root(args.params[0].as_ref());

    let path = vm!(self, heap).get_string(path_ref)?;

    // A JDK library that links HotSpot's libjvm (libjava, libnet, libnio, ...)
    // is never dlopen-ed: jvmcraft is the VM and implements its JNI natives in
    // Rust. Anything else is loaded 1:1 with NativeLibraries.c
    // Java_jdk_internal_loader_NativeLibraries_load.
    let is_jdk_lib = path.starts_with(java_home());
    let skip_load = is_jdk_lib && crate::runtime::nativelibs::needs_libjvm(&path);

    let loaded = if skip_load {
      true
    } else {
      match vm!(self, nativelibs).load_library(&path) {
        Ok(handle) => {
          log::debug!("[LIB_LOAD] SUCCESS: {}", path);
          let onload = vm!(self, nativelibs).jni_onload();
          let vm = crate::runtime::jni::java_vm(self);
          let onload_version = onload.map(|f| crate::runtime::jni::call_native(self, |_| Ok(()),
            |()| unsafe { f(vm, std::ptr::null_mut()) }, |version| version)).transpose()?;
          if self.has_pending() { return Ok(types::Slot::NONE); }
          // No JNI_OnLoad → JNI 1.1 (NativeLibraries.c). Then publish jniVersion
          // and the handle that findEntry0 dlsym's against.
          let lib = vm!(self, heap).get_obj_view(lib_ref.get())?;
          lib.put_field("jniVersion", types::Slot::int(onload_version.unwrap_or(0x0001_0001)))?;
          lib.put_field("handle", types::Slot::long(handle as i64))?;
          true
        }
        Err(e) => {
          log::warn!("Failed to load native library {}: {}", path, e);
          false
        }
      }
    };

    Ok(types::Slot::int(loaded as i32))
  }

  pub(crate) fn exec_native_get_native_map(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let path_ref = args.params[0].as_ref();

    let path_str = vm!(self, heap).get_string(path_ref)?;

    // Memory-map the jimage file (lib/modules) using mmap for zero-copy access
    match std::fs::File::open(&path_str) {
      Ok(file) => {
        let len = file.metadata().map(|m| m.len()).unwrap_or(0) as usize;
        if len == 0 {
          warn!("Empty jimage file: {}", path_str);
          return Ok(types::Slot::NULL);
        }
        let addr = unsafe {
          libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            std::os::unix::io::AsRawFd::as_raw_fd(&file),
            0,
          )
        };
        if addr == libc::MAP_FAILED {
          warn!("mmap failed for {}", path_str);
          return Ok(types::Slot::NULL);
        }
        // Register with native memory tracker so is_valid checks pass
        vm!(self, nativememory).register(addr as u64, len as u64);
        // Allocate a DirectByteBuffer wrapping this native memory
        let bb_obj_ref = self.new_instance("java/nio/DirectByteBuffer")?;
        let bb = vm!(self, heap).get_obj_view(bb_obj_ref)?;
        bb.put_field("address", types::Slot::long(addr as i64))?;
        bb.put_field("capacity", types::Slot::int(len as i32))?;
        bb.put_field("limit", types::Slot::int(len as i32))?;
        Ok(types::Slot::obj_ref(bb_obj_ref))
      }
      Err(e) => {
        warn!("Could not map native image {}: {}", path_str, e);
        Ok(types::Slot::NULL)
      }
    }
  }

  pub(crate) fn exec_native_open0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let mode = args.params[2].as_int() as libc::mode_t;

    let flags = args.params[1].as_int() as libc::c_int;

    let path_addr = args.params[0].as_long() as u64;

    let c_path = vm!(self, nativememory).read_string(path_addr)?;

    let _path = Path::new(&c_path);

    let cstr = CString::new(c_path.clone())?;

    let fd = self.blocking_native(true, || unsafe { libc::open(cstr.as_ptr(), flags, mode as libc::c_uint) });

    if fd < 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }

    Ok(types::Slot::int(fd))
  }

  /// Validate a `Class.forName(String)` binary name the way the JDK does.
  /// Accepts dotted class names (java.lang.Object) and well-formed array
  /// descriptors ([I, [[Ljava.lang.Object;). Rejects primitive names, slashes,
  /// and malformed array descriptors.
  fn is_valid_forname_binary_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') {
      return false;
    }
    if let Some(rest) = name.strip_prefix('[') {
      // Array: one-or-more '[' then a component descriptor.
      let comp = rest.trim_start_matches('[');
      if comp.is_empty() {
        return false; // "[", "[[" — no element type
      }
      let first = comp.as_bytes()[0] as char;
      match first {
        // Primitive element: exactly one descriptor char, nothing trailing.
        'B' | 'C' | 'D' | 'F' | 'I' | 'J' | 'S' | 'Z' => comp.len() == 1,
        // Object element: L<binary-name>; with no embedded '[' or trailing junk.
        'L' => {
          comp.ends_with(';')
            && comp.len() > 2
            && !comp[1..comp.len() - 1].contains('[')
            && !comp[1..comp.len() - 1].contains(';')
        }
        _ => false, // "[int", "[V", "[L" (no ';'), etc.
      }
    } else {
      // Non-array: must NOT be a bare primitive descriptor/name and must not
      // contain array/descriptor punctuation.
      !matches!(name,
        "int" | "long" | "short" | "byte" | "char" | "boolean" | "float" | "double" | "void"
        | "I" | "J" | "S" | "B" | "C" | "Z" | "F" | "D" | "V")
        && !name.contains('[')
        && !name.contains(';')
    }
  }

  pub(crate) fn exec_native_for_name0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let _caller_class = args.params[3];

    let loader = args.params[2];

    let initialize = args.params[1].as_int() != 0;

    let name_ref = args.params[0].as_ref();

    let name = vm!(self, heap).get_string(name_ref)?;

    // Class.forName(String) takes a BINARY name. Reject inputs the JDK rejects
    // with ClassNotFoundException (Mauve Class.ClassTest.test_forName):
    //   - primitive names ("int", "boolean", … — you can't get a primitive)
    //   - slashes ("java/lang/Object" — only dotted binary names allowed)
    //   - malformed array descriptors ("[int", "[II", "[L;", "[L[I;",
    //     "[Ljava.lang.Object" without ';', trailing junk, …)
    // Without this we leniently loaded primitives/malformed arrays and returned
    // a bogus Class instead of throwing.
    if !Self::is_valid_forname_binary_name(&name) {
      self.pending_exception = Some(
        self.alloc_exception_msg("java/lang/ClassNotFoundException", &name).0);
      return Ok(types::Slot::NONE);
    }

    // Convert from "java.lang.String" to "java/lang/String"
    let internal_name = name.replace('.', "/");

    // SystemDictionary::resolve_array_class_or_null starts with the element class.
    let element = internal_name.trim_start_matches('[');
    let element = if element.len() == internal_name.len() { Some(element) } else { element.strip_prefix('L').and_then(|e| e.strip_suffix(';')) };
    let not_found = |jt: &mut Self, name: &str| -> color_eyre::Report { jt.alloc_exception_msg("java/lang/ClassNotFoundException", name).into() };
    let mut class = internal_name.clone();
    if let Some(element) = element {
      if loader.is_null() {
        // With the VM's names.
        if !vm!(self, class_loader).modulemanager.is_boot_class(element) { return Err(not_found(self, &internal_name)); }
        if let Err(e) = vm!(self, class_loader).load_class(element) {
          return Err(if e.to_string().starts_with("ClassNotFoundException: ") { not_found(self, &internal_name) } else { e });
        }
      } else {
        let java_name = element.replace('/', ".");
        let mirror = match self.find_loaded_class(loader.as_ref(), element)? {
          Some(mirror) => types::Slot::obj_ref(mirror),
          None => {
            // SystemDictionary::load_instance_class_impl: the loader is asked in Java.
            let kind = vm!(self, heap).get_obj_view(loader.as_ref())?.get_classname().to_owned();
            let loader = self.gc_root(loader.as_ref());
            let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &java_name)?;
            let mirror = self.call_and_resolve_method(&kind, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[types::Slot::obj_ref(loader.get()), types::Slot::obj_ref(name)])?;
            if self.has_pending() { return Ok(types::Slot::NONE); }
            mirror
          }
        };
        if mirror.is_null() { return Err(not_found(self, &java_name)); }
        // By the VM's name, which is another one if two loaders have a class of this name.
        let found = vm!(self, heap).mirror_name(mirror.as_ref())?.to_string();
        class = if element.len() == internal_name.len() { found } else { internal_name.replace(element, &found) };
      }
    }
    vm!(self, class_loader).load_class(&class)?;
    if initialize { self.init_class(&class)?; }
    Ok(types::Slot::obj_ref(vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), &class)?.get_ref()))
  }

  pub(crate) fn exec_native_get_declared_methods0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let public_only = args.params[0].as_int() != 0;

    // Get the `Class` object (this)
    let class_ref = args.recv().as_ref();

    // Primitives and void have no backing ClassFile and no declared methods;
    // return an empty array (HotSpot does too).
    if self.class_obj_is_primitive(class_ref)? {
      let array_ref = vm!(self, heap).alloc_array("java/lang/reflect/Method", vec![], 0)?;
      return Ok(types::Slot::obj_ref(array_ref));
    }

    // Get the internal name of the class from the Class object
    let class_name = vm!(self, heap).mirror_name(class_ref)?;

    let class_info = vm!(self, class_loader).get(class_name)?;

    let methods = class_info.get_methods();


    // Create array of Method objects
    let mut method_objs: Vec<types::Slot> = Vec::with_capacity(methods.len());

    for (idx, method) in methods.iter().enumerate() {
      // HotSpot Class.getDeclaredMethods excludes instance/class initializers:
      // <init> is returned by getDeclaredConstructors, <clinit> is never
      // exposed. Including them here inflated the method count (Mauve
      // classInfo.getDeclaredMethods checks the exact length).
      let mname = method.get_name();
      if mname == "<init>" || mname == "<clinit>" {
        continue;
      }
      if !public_only || method.is_public() {
        let method_obj =
          vm!(self, heap)
            .alloc_reflect_method( vm_mut!(self, class_loader), class_name, method, idx as i32)?;

        method_objs.push(types::Slot::obj_ref(method_obj));
      }
    }

    let array_ref = vm!(self, heap).alloc_array(
      "Ljava/lang/reflect/Method;",
      method_objs.clone(),
      method_objs.len(),
    )?;

    // Clear reflectionData cache to ensure fresh Method objects are used
    if let Ok(class_obj) = vm!(self, heap).get_obj_view(class_ref) {
      let _ = class_obj.put_field("reflectionData", types::Slot::NULL);
    }

    Ok(types::Slot::obj_ref(array_ref))
  }

  pub(crate) fn exec_native_get_constant_pool(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let [class_obj_ref] = self.init_class_with("jdk/internal/reflect/ConstantPool", [args.recv().as_ref()])?;

    let class_name = vm!(self, heap).mirror_name(class_obj_ref)?;

    let class_obj_ref = vm!(self, heap)
      .get_class_instance( vm_mut!(self, class_loader), class_name)?
      .get_ref();

    // Simulate creating a new ConstantPool object
    let cp_obj = vm!(self, heap)
      .alloc_obj( vm_mut!(self, class_loader), "jdk/internal/reflect/ConstantPool")?;

    let cp_instance = vm!(self, heap).get_obj_view(cp_obj)?;

    cp_instance.put_field("constantPoolOop", types::Slot::obj_ref(class_obj_ref))?;

    // Optionally store a raw constant pool or reference ID
    // e.g., cp_instance.new_field("index", Type::Integer(123))?;
    Ok(types::Slot::obj_ref(cp_obj))
  }

  pub(crate) fn exec_native_invoke0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let args_array = args.params[2].as_ref();

    let target_obj = args.params[1];

    let method_obj = args.params[0].as_ref();

    let method_inst = vm!(self, heap).get_obj_view(method_obj)?;

    let method_name = vm!(self, heap)
      .get_string(method_inst.get_field("name")?.as_ref())?;

    let class_ref = method_inst.get_field("clazz")?.as_ref();
    let method_slot = method_inst.get_field("slot")?.as_int() as usize;

    let declaring_class = vm!(self, heap).mirror_name(class_ref).map(str::to_string)
      .or_else(|_| {
        let class_inst = vm!(self, heap).get_obj_view(class_ref)?;
        let name_ref = class_inst.get_field("name")?.as_ref();
        vm!(self, heap).get_string(name_ref)
      })?;

    let method_type = vm!(self, class_loader).get_method_descriptor_by_slot(&declaring_class, method_slot)?;

    // HotSpot: Reflection::invoke — virtual dispatch uses the target object's
    // actual class, not the declaring class (handles interface methods correctly).
    let resolve_class = if !target_obj.is_null() {
      let target_ref = target_obj.as_ref();
      vm!(self, heap).get_obj_view(target_ref)?.get_classname().to_owned()
    } else {
      declaring_class.clone()
    };

    // Resolve to the Method* and read its declaring class through holder().
    let method_mptr = vm!(self, class_loader)
        .resolve_method_ptr(&resolve_class, &method_name, &method_type, true)
        .or_else(|| vm!(self, class_loader).resolve_method_ptr(&declaring_class, &method_name, &method_type, true))
        .ok_or_else(|| eyre!("MethodNotFound: {}.{}{}", resolve_class, method_name, method_type))?;
    let method_class: String = {
        let h = unsafe { &*method_mptr }.holder();
        if h.is_null() { resolve_class.to_string() } else { unsafe { &*h }.get_name().to_string() }
    };

    let array_args = vm!(self, heap).get_array_view(args_array)?;
    let elements: Vec<types::Slot> = array_args.iter().collect();

    let mut args = vec![];

    if !target_obj.is_null() {
      args.push(types::Slot::obj_ref(target_obj.as_ref()));
    }

    // Unbox Object[] args to match method parameter types
    let param_types = crate::utils::parse_parameter_types(
      crate::utils::get_parameters_type_descriptor(&method_type),
    ).iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for (i, elem) in elements.iter().enumerate() {
      if i >= param_types.len() { break; }
      let pt = &param_types[i];
      let arg = match pt.as_str() {
        "I" | "B" | "S" | "C" | "Z" | "J" | "F" | "D" => {
          let unboxed = self.unbox_if_needed(*elem)?;
          // Convert Slot back to Type for call_and_resolve_method args
          match pt.as_str() {
            "J" => types::Slot::long(unboxed.as_long()),
            "F" => types::Slot::float(unboxed.as_float()),
            "D" => types::Slot::double(unboxed.as_double()),
            _ => types::Slot::int(unboxed.as_int()),
          }
        }
        _ => {
          let r = elem.as_ref();
          if r == 0 { types::Slot::NULL } else { types::Slot::obj_ref(r) }
        }
      };
      args.push(arg);
    }

    // Step 3: Push method frame and invoke
    let ret = self.call_and_resolve_method(&method_class, &method_name, &method_type, &args)?;

    // void methods return None internally, but reflection wraps as null Object
    // Primitive results must be boxed (Method.invoke returns Object)
    let ret_desc = crate::utils::get_return_type_descriptor(&method_type);
    let result = if ret_desc == "V" {
      types::Slot::NULL
    } else if ret_desc == "I" || ret_desc == "B" || ret_desc == "S" || ret_desc == "C" || ret_desc == "Z" {
      self.box_int(ret.as_int())?
    } else if ret_desc == "J" {
      self.box_long(ret.as_long())?
    } else if ret_desc == "F" {
      self.box_float(ret.as_float())?
    } else if ret_desc == "D" {
      self.box_double(ret.as_double())?
    } else {
      ret // ObjectRef/ArrayRef — already a slot
    };
    Ok(result)
  }

  pub(crate) fn exec_native_init_ids(&mut self) -> Result<types::Slot> {
    warn!("IOUtil.initIDs: not fully implemented");

    let class = vm!(self, class_loader).get_mut("java/io/FileDescriptor")?;

    class.put_static_field("fd", types::Slot::int(1))?;

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_fileoutputstream_initids(&mut self) -> Result<types::Slot> {
    warn!("FileOutputStream.initIDs: not fully implemented");

    let class = vm!(self, class_loader).get_mut("java/io/FileDescriptor")?;

    class.put_static_field("fd", types::Slot::int(1))?;

    Ok(types::Slot::NONE)
  }



  thread_local! {
      static NATIVE_THREAD_ID: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
  }

  pub(crate) fn exec_native_thread_init(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/NativeThread.init(): not fully implemented");

    Self::NATIVE_THREAD_ID.with(|id| {
      if id.get() == 0 {
        let new_id = self.alloc_new_native_tid();

        id.set(new_id);
      }
    });

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_thread_current0(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/NativeThread.current0(): not fully implemented");

    let tid = Self::NATIVE_THREAD_ID.with(|id| {
      if id.get() == 0 {
        let new_id = self.alloc_new_native_tid();

        id.set(new_id);
      }

      id.get()
    });

    Ok(types::Slot::long(tid))
  }

  pub(crate) fn exec_native_pread0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let position = args.params[3].as_long() as libc::off_t;

    let len = args.params[2].as_int() as usize;

    let address = args.params[1].as_long() as u64;

    let fd_obj = args.params[0].as_ref();

    // Extract file descriptor from java/io/FileDescriptor.fd
    let fd_inst = vm!(self, heap).get_obj_view(fd_obj)?;

    let raw_fd = fd_inst.get_field("fd")?.as_int() as RawFd;

    let ret = self.blocking_native(true, || unsafe { libc::pread(raw_fd, address as *mut libc::c_void, len, position) });

    if ret < 0 {
      return Ok(types::Slot::int(-1));
    }

    // JDK convertReturnVal(reading=JNI_TRUE): a read of 0 bytes means EOF,
    // which is -1 in Java. Returning a raw 0 makes callers (e.g. Minecraft's
    // RegionFile header read) treat an empty/at-EOF file as a truncated header.
    if ret == 0 {
      return Ok(types::Slot::int(-1));
    }

    Ok(types::Slot::int(ret as i32))
  }

  pub(crate) fn exec_native_size0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd_obj = args.params[0].as_ref();

    let fd_inst = vm!(self, heap).get_obj_view(fd_obj)?;

    let fd = fd_inst.get_field("fd")?.as_int() as RawFd;

    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };

    let result = unsafe { libc::fstat(fd, &mut stat_buf) };

    if result != 0 {
      Ok(types::Slot::long(-1))
    } else {
      Ok(types::Slot::long(stat_buf.st_size))
    }

  }

  pub(crate) fn exec_native_allocation_granularity0(&mut self) -> Result<types::Slot> {
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGE_SIZE) };

    let granularity = if page_size > 0 { page_size } else { 4096 };

    Ok(types::Slot::long(granularity as i64))
  }

  pub(crate) fn exec_native_class_is_interface(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_obj_ref = args.recv().as_ref();

    let is_interface = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_obj_ref)?.is_interface();

    Ok(types::Slot::int(is_interface as i32))
  }

  pub(crate) fn exec_native_get_declared_constructors0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let [class_ref] = self.init_class_with("java/lang/reflect/Constructor", [args.recv().as_ref()])?;
    let public_only = args.params[0].as_int() != 0;

    // Primitives and void have no backing ClassFile and no constructors; return
    // an empty array (HotSpot does too). Used by ObjectStreamClass.computeDefaultSUID.
    if self.class_obj_is_primitive(class_ref)? {
      let array = vm!(self, heap).alloc_array("java/lang/reflect/Constructor", vec![], 0)?;
      return Ok(types::Slot::obj_ref(array));
    }

    // Resolve the class object
    let class_name = vm!(self, heap).mirror_name(class_ref)?.to_string();

    let mut constructors = vec![];

    // (descriptor, access_flags, generic_signature, method_slot)
    let mut method_names = vec![];

    let methods = vm!(self, class_loader).get(&class_name)?.get_methods();

    for (idx, method) in methods.iter().enumerate() {
      if method.get_name() == "<init>" {
        if public_only && (!method.is_public()) {
          continue;
        }

        method_names.push((
          method.get_descriptor().to_string(),
          method.get_access_flags(),
          method.get_generic_signature().map(|s| s.to_string()),
          idx as i32,
          method.get_thrown_exceptions(),
        ));
      }
    }

    for method in method_names {
      let param_types = get_argument_classnames(&method.0);

      let mut param_types_args = vec![];

      for p in param_types {
        let p = &descriptor_to_classname(&p);

        let class = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), p)?;

        param_types_args.push(types::Slot::obj_ref(class.get_ref()));
      }

      let param_types_args_len = param_types_args.len();

      let param_array =
        vm!(self, heap)
          .alloc_array("java/lang/Class", param_types_args, param_types_args_len)?;

      let generic_sig = if let Some(ref gs) = method.2 {
        types::Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), gs)?)
      } else { types::Slot::NULL };

      // exceptionTypes: resolve the throws-clause class names to Class objects.
      // Must be non-null (an empty array if no throws) — Constructor.toString()
      // iterates this field and NPEs on null.
      let mut exc_args = vec![];
      for exc_name in &method.4 {
        let class = vm!(self, heap).get_class_instance(vm_mut!(self, class_loader), exc_name)?;
        exc_args.push(types::Slot::obj_ref(class.get_ref()));
      }
      let exc_len = exc_args.len();
      let exc_array = vm!(self, heap).alloc_array("java/lang/Class", exc_args, exc_len)?;

      let ctor_ref = vm!(self, heap)
        .alloc_obj( vm_mut!(self, class_loader), "java/lang/reflect/Constructor")?;

      let ctor_inst = vm!(self, heap).get_obj_view(ctor_ref)?;

      ctor_inst.put_field("clazz", types::Slot::obj_ref(class_ref))?;
      ctor_inst.put_field("slot", types::Slot::int(method.3))?;
      ctor_inst.put_field("signature", generic_sig)?;
      ctor_inst.put_field("parameterTypes", types::Slot::obj_ref(param_array))?;
      ctor_inst.put_field("exceptionTypes", types::Slot::obj_ref(exc_array))?;
      ctor_inst.put_field("modifiers", types::Slot::int(method.1 as i32))?;

      constructors.push(types::Slot::obj_ref(ctor_ref));
    }

    let constructors_len = constructors.len();

    let array = vm!(self, heap).alloc_array(
      "java/lang/reflect/Constructor",
      constructors,
      constructors_len,
    )?;

    Ok(types::Slot::obj_ref(array))
  }

  pub(crate) fn exec_native_get_modifiers(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_ref = args.recv().as_ref();

    // JVM_GetClassModifiers == Klass::compute_modifier_flags (see
    // ClassLoader::mirror_modifier_flags for the primitive/array/instance cases).
    // Primitive mirrors are recognised by the mirror itself, not by name lookup.
    let modifiers = if self.class_obj_is_primitive(class_ref)? {
      crate::class_loader::loader::BASIC_TYPE_MIRROR_MODIFIERS
    } else {
      let class_name = vm!(self, heap).mirror_name(class_ref)?;
      vm!(self, class_loader).mirror_modifier_flags(class_name)?
    };

    Ok(types::Slot::int(modifiers))
  }

  pub(crate) fn exec_native_new_instance0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // args can be null (meaning no arguments) — handle before pop_array_ref which throws on Null
    let args_val = args.params[1];
    let args_array_ref = args_val.as_ref(); // 0 if null (no args), otherwise array ref

    let ctor_obj_ref = args.params[0].as_ref();

    let ctor_obj = vm!(self, heap).get_obj_view(ctor_obj_ref)?;

    let clazz_ref = ctor_obj.get_field("clazz")?.as_ref();

    let ctor_slot = ctor_obj.get_field("slot")?.as_int() as usize;

    let clazz_name = vm!(self, heap).mirror_name(clazz_ref).map(str::to_string)
      .or_else(|_| {
        let clazz_obj = vm!(self, heap).get_obj_view(clazz_ref)?;
        let name_ref = clazz_obj.get_field("name")?.as_ref();
        vm!(self, heap).get_string(name_ref)
      })?;

    let descriptor = vm!(self, class_loader).get_method_descriptor_by_slot(&clazz_name, ctor_slot)?;

    // Ensure class is initialized before construction (like HotSpot's ensure_initialized)
    let slash_name = crate::utils::dotclass_to_class(&clazz_name);
    let [args_array_ref] = self.init_class_with(&slash_name, [args_array_ref])?;

    // Pin `new_obj` across the constructor call: call_and_resolve_method runs the
    // <init> bytecode, which hits safepoint polls → a GC can MOVE new_obj mid-call.
    // A bare `let new_obj: ju4` would then dangle (pushed stale at the end → wild
    // ref). Hold it as a GcRoot (evacuated + updated in place) and read the current
    // address back via get(). 1:1 with HotSpot Reflection::new_instance holding the
    // new oop in a Handle across the constructor.
    let new_obj0 = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), &clazz_name)?;
    let new_obj_root = self.gc_root(new_obj0);
    let new_obj = new_obj_root.get();

    // Prepare arguments
    let mut args = vec![types::Slot::obj_ref(new_obj)];

    if args_array_ref != 0 {
    let array = vm!(self, heap).get_array_view(args_array_ref)?;

    for arg in array.refs() {
      let r = arg.as_ref();
      if r == 0 {
        args.push(types::Slot::NULL);
      } else {
          let obj = vm!(self, heap).get_obj_view(r)?;

          if obj.is_primitive() {
            let value = obj.get_field("value")?;
            args.push(value);
          } else {
            args.push(types::Slot::obj_ref(obj.get_ref()));
          }
      }
    }
    } // end if args_array_ref != 0

    let ctor_result = self.call_and_resolve_method(&clazz_name, "<init>", &descriptor, &args);
    if let Err(e) = ctor_result {
      // Like HotSpot: wrap constructor exceptions in InvocationTargetException
      self.pending_exception = Some(self.alloc_exception_msg("java/lang/reflect/InvocationTargetException", &format!("{}", e)).0); return Ok(types::Slot::NONE);
    }

    // Result of <init> is always void, but we return the new instance. Re-read
    // through the root: a GC during the constructor may have moved new_obj, so the
    // pre-call `new_obj` binding is stale — get() yields the current address.
    Ok(types::Slot::obj_ref(new_obj_root.get()))
  }

  pub(crate) fn exec_native_is_assignable_from(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let other_class_obj = args.params[0].as_ref();

    let this_class_obj = args.recv().as_ref();

    // JVM_IsAssignableFrom: a primitive mirror is assignable only from
    // itself; otherwise other's klass must be a subtype of this klass.
    let this_k = vm!(self, heap).mirror_klass(this_class_obj)?;
    let other_k = vm!(self, heap).mirror_klass(other_class_obj)?;
    let result = if this_k.is_null() || other_k.is_null() {
      this_class_obj == other_class_obj
    } else {
      self.klass_is_subtype_of(other_k, this_k)?
    };

    Ok(types::Slot::int(result as i32))
  }

  /// True if `class_obj` is a `java/lang/Class` instance representing a
  /// primitive type or void. These have no backing ClassFile, so reflective
  /// natives must short-circuit before trying to resolve the inner class
  /// (which would throw ClassNotFoundException on the primitive's own name).
  pub(crate) fn class_obj_is_primitive(&mut self, class_obj: ju4) -> Result<bool> {
    // java_lang_Class::is_primitive: a primitive mirror has no klass.
    Ok(vm!(self, heap).mirror_klass(class_obj)?.is_null())
  }

  /// Klass::is_subtype_of over ClassFiles. Array-to-array follows
  /// ObjArrayKlass::compute_is_subclass_of (element klasses, recursively; a
  /// primitive array is only a subtype of itself). Everything else uses the
  /// primary/secondary supers display — an array's supers are Object,
  /// Cloneable and Serializable. Supers not yet built are built once (HotSpot
  /// has them from link time).
  pub(crate) fn klass_is_subtype_of(
    &mut self,
    sub: *const crate::class_loader::class_file::ClassFile,
    sup: *const crate::class_loader::class_file::ClassFile,
  ) -> Result<bool> {
    if sub == sup { return Ok(true); }
    // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
    let (sb, sp) = unsafe { (&*sub, &*sup) };
    if sb.is_array_klass && sp.is_array_klass {
      if !sb.array_element_is_ref || !sp.array_element_is_ref {
        return Ok(false);
      }
      let se = vm_mut!(self, class_loader).array_element_klass(sb)?;
      let pe = vm_mut!(self, class_loader).array_element_klass(sp)?;
      return self.klass_is_subtype_of(se, pe);
    }
    self.klass_super_depth(sb)?;
    let td = self.klass_super_depth(sp)?;
    Ok(sb.is_subtype_of(sup, td))
  }

  /// aastore element check (TemplateTable::aastore / ObjArrayKlass):
  /// value->klass()->is_subtype_of(array->element_klass()).
  pub(crate) fn aastore_type_ok(&mut self, array_ref: u64, value_ref: u64) -> Result<bool> {
    let ak = vm!(self, heap).obj_klass(array_ref);
    let vk = vm!(self, heap).obj_klass(value_ref);
    if ak.is_null() || vk.is_null() {
      return Err(eyre!("aastore: array {:#x} or value {:#x} has no klass", array_ref, value_ref));
    }
    // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
    let ek = vm_mut!(self, class_loader).array_element_klass(unsafe { &*ak })?;
    self.klass_is_subtype_of(vk, ek)
  }

  /// The klass's super_depth, building its supers on first use.
  fn klass_super_depth(&mut self, k: &crate::class_loader::class_file::ClassFile) -> Result<u8> {
    if let Some(d) = k.super_depth_if_built() { return Ok(d); }
    // SAFETY: the name lives in the Box-pinned ClassFile.
    let name: &str = unsafe { &*(k.get_name() as *const str) };
    vm_mut!(self, class_loader).build_supers(name)?;
    k.super_depth_if_built().ok_or_else(|| eyre!("supers of {} not built", name))
  }

  pub(crate) fn exec_native_get_superclass(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let class_ref = args.recv().as_ref();

    // Per JLS / Class.getSuperclass(): primitives and void have no superclass.
    // A primitive Class object has no backing ClassFile, so resolving an inner
    // class / parent name would fail (CNFE on the primitive's own name, e.g.
    // "boolean"). Observed: ObjectStreamClass.<init> -> Class.isRecord ->
    // getSuperclass on boolean.class threw ClassNotFoundException, breaking
    // Class serialization.
    if self.class_obj_is_primitive(class_ref)? {
      return Ok(types::Slot::NULL);
    }

    let class_inner = vm!(self, heap)
      .get_class_from_class_obj( vm_mut!(self, class_loader), class_ref)?;

    // Per JLS / Class.getSuperclass(): returns null for Object, interfaces,
    // primitives, and void. Class files for interfaces still set
    // super_name = java/lang/Object, but the public API must hide that.
    // Bug encountered: Class.getAnnotations on annotation interfaces
    // (jdk.jfr.Label) recursed via Class.createAnnotationData →
    // superClass.annotationData() with the spurious Object superclass,
    // and the recursion's Object branch returned null somewhere in the
    // chain causing downstream NPEs in TypeLibrary.createAnnotationType.
    if class_inner.get_name() == "java/lang/Object" || class_inner.is_interface() {
      Ok(types::Slot::NULL)
    } else {
      let super_class_name = class_inner.get_parent_name().to_owned();

      let super_class_obj_ref = vm!(self, heap)
        .get_class_instance( vm_mut!(self, class_loader), &super_class_name)?
        .get_ref();

      Ok(types::Slot::obj_ref(super_class_obj_ref))
    }

  }

  pub(crate) fn exec_native_define_module0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let packages_arr = args.params[4].as_ref(); // [Ljava/lang/Object;
    let location_obj = args.params[3].as_ref(); // location String (can be null)
    let version_obj = args.params[2].as_ref(); // version String (can be null)
    let is_open = args.params[1].as_int(); // boolean 1/0
    let module_obj = args.params[0].as_ref(); // this Module object

    // Get module name from the Module object's 'name' field
    let name_field = vm!(self, heap).get_obj_view(module_obj)?.get_field("name")?;
    let module_name = if !name_field.is_null() {
      vm!(self, heap).get_string(name_field.as_ref())?
    } else {
      "unnamed".to_string()
    };

    let version = if version_obj != 0 {
      Some(vm!(self, heap).get_string(version_obj)?)
    } else {
      None
    };

    let _location = if location_obj != 0 {
      vm!(self, heap).get_string(location_obj).unwrap_or_default()
    } else {
      String::new()
    };

    let mut packages = Vec::new();

    if packages_arr != 0 {
      let array = vm!(self, heap).get_array_view(packages_arr)?;

      for elem in array.refs() {
        let elem_ref = elem.as_ref();

        if elem_ref != 0 {
          let pkg_name = vm!(self, heap).get_string(elem_ref)?;

          packages.push(pkg_name);
        }
      }
    }

    // Use JMODS filesystem path as location (for class loading)
    let fs_location = format!("{}/{}", modules(), module_name);
    let is_boot = vm!(self, heap).get_obj_view(module_obj)?.get_field("loader")?.is_null();
    vm!(self, class_loader).modulemanager.add(
      module_obj,
      &module_name,
      is_open != 0,
      is_boot,
      version,
      fs_location,
      packages,
    );

    // Ensure the Module Java object has its 'name' field set
    let name_str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &module_name)?;
    vm!(self, heap).get_obj_view(module_obj)?.put_field("name", types::Slot::obj_ref(name_str))?;

    // Like HotSpot's patch_javabase_entries: only java.base patches previously
    // loaded class mirrors. Other modules' classes get the correct module at load time.
    if module_name == "java.base" {
      let class_names: Vec<String> = vm!(self, heap).get_class_names_iter().into_iter()
        .filter(|cn| {
          // A primitive type isn't in a package.
          let of = if crate::runtime::types::is_primitive(cn) || crate::utils::PrimitiveType::from_descriptor(cn).is_some() { "java/lang/Object" } else { cn };
          vm!(self, class_loader).modulemanager.get_module_by_class(of).is_ok_and(|m| m.get_name() == module_name)
        })
        .collect();
      for cn in &class_names {
        if let Some(class_ref) = vm!(self, heap).get_class_ref(cn) {
          let _ = vm!(self, heap).get_obj_view(class_ref)
            .and_then(|obj| obj.put_field("module", types::Slot::obj_ref(module_obj)));
        }
      }
    }

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_long_bits_to_double(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let bits = args.params[0].as_long();

    let value = f64::from_bits(bits as u64);

    Ok(types::Slot::double(value))
  }

  pub(crate) fn exec_native_add_reads0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let target_module_ref = args.params[1].as_ref(); // other
    let source_module_ref = args.params[0].as_ref(); // 'this' module
    if source_module_ref == 0 || target_module_ref == 0 {
      // Should not crash on null
      return Ok(types::Slot::NONE);
    }

    // Modules are keyed by NAME now (1:1 with HotSpot's ModuleEntryTable keyed by
    // Symbol name), so resolve each oop→name by reading the Module.name field off
    // the oop (moves with the object; no oop-keyed table). The reads list holds
    // target module NAMES (HotSpot: ModuleEntry*), not oops.
    let source_name = self.module_name_from_oop(source_module_ref)?;
    let target_name = self.module_name_from_oop(target_module_ref)?;
    vm!(self, class_loader).modulemanager.with_module_mut(&source_name, |m| m.add_read(target_name))?;

    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_add_exports_to_all0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let package_name_ref = args.params[1].as_ref(); // String
    let module_ref = args.params[0].as_ref(); // Module
    let package_name = vm!(self, heap).get_string(package_name_ref)?;

    let module_name = self.module_name_from_oop(module_ref)?;
    vm!(self, class_loader).modulemanager.with_module_mut(&module_name, |m| m.add_export_all(package_name))?;

    Ok(types::Slot::NONE)
  }

  /// All unnamed modules are one entry here.
  pub(crate) fn exec_native_add_exports_to_all_unnamed0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let package_name = vm!(self, heap).get_string(args.params[1].as_ref())?;
    let module_name = self.module_name_from_oop(args.params[0].as_ref())?;
    vm!(self, class_loader).modulemanager.with_module_mut(&module_name, |m| m.add_export_to_module("unnamed".to_owned(), package_name))?;
    Ok(types::Slot::NONE)
  }

  pub(crate) fn exec_native_add_exports0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let target_ref = args.params[2].as_ref(); // Module (can be null for unconditional export)
    let package_name_ref = args.params[1].as_ref(); // String
    let source_ref = args.params[0].as_ref(); // Module

    let package_name = vm!(self, heap).get_string(package_name_ref)?;

    let source_name = self.module_name_from_oop(source_ref)?;
    if target_ref == 0 {
      // Unconditional export (to all modules)
      vm!(self, class_loader).modulemanager.with_module_mut(&source_name, |m| m.add_export_all(package_name))?;
    } else {
      // Qualified export (to specific module) — exports keyed by target module NAME.
      let target_name = self.module_name_from_oop(target_ref)?;
      vm!(self, class_loader).modulemanager.with_module_mut(&source_name, |m| m.add_export_to_module(target_name, package_name))?;
    }

    Ok(types::Slot::NONE)
  }

  /// Resolve a java.lang.Module oop to its module name by reading the Module.name
  /// String field off the oop. Modules are keyed by name (1:1 with HotSpot's
  /// ModuleEntryTable keyed by Symbol), so callers holding only the oop resolve it
  /// here — a field access that moves with the object, never an oop-keyed table.
  fn module_name_from_oop(&mut self, module_ref: ju4) -> Result<String> {
    let name_field = vm!(self, heap).get_obj_view(module_ref)?.get_field("name")?;
    // A Module with a null `name` is the UNNAMED module — HotSpot's addReads0
    // handles name_oop == nullptr explicitly. define_module0 registers it under
    // "unnamed", so resolve to the SAME key here (not an error).
    if name_field.is_null() {
      return Ok("unnamed".to_string());
    }
    vm!(self, heap).get_string(name_field.as_ref())
  }

  pub(crate) fn exec_native_fileoutputstream_write_bytes(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    self.io_write_bytes(args.recv().as_ref(), args.params[0].as_ref(), args.params[1].as_int(), args.params[2].as_int())
  }

  /// FileOutputStream.write(int b, boolean append) — write a single byte.
  /// HotSpot: io_util.c writeSingle, only the low 8 bits are written.
  pub(crate) fn exec_native_fileoutputstream_write(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    self.io_write_single(args.recv().as_ref(), args.params[0].as_int())
  }

  /// InetAddressImpl.lookupAllHostAddr(String host, int characteristics)
  /// -> InetAddress[]. 1:1 with Inet6AddressImpl.c: getaddrinfo(host), then
  /// build Inet4Address/Inet6Address objects (via their (String,byte[])
  /// constructors — the same effect as the C's NewObject + setInetAddress_addr
  /// / setInet6Address_ipaddress + setInetAddress_hostName). The family filter
  /// and result ordering follow the LookupPolicy characteristics bits
  /// (net_util.c lookupCharacteristicsToAddressFamily + the IPV4_FIRST/
  /// IPV6_FIRST ordering). On failure we throw UnknownHostException, exactly
  /// as the native does via NET_ThrowByNameWithLastError.
  pub(crate) fn exec_native_lookup_all_host_addr(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // Args were pushed receiver-first: [this, host, characteristics].
    let characteristics = args.params[1].as_int();
    let host_ref = args.params[0].as_ref();
    let _this = args.recv();

    if host_ref == 0 {
      self.pending_exception = Some(
        self.alloc_exception_msg("java/lang/NullPointerException", "host argument is null").0);
      return Ok(types::Slot::NONE);
    }
    let host = vm!(self, heap).get_string(host_ref)?;

    // LookupPolicy characteristics bits (java.net.spi.InetAddressResolver$LookupPolicy).
    const IPV4: i32 = 1 << 0;
    const IPV6: i32 = 1 << 1;
    const IPV4_FIRST: i32 = 1 << 2;
    const IPV6_FIRST: i32 = 1 << 3;

    // lookupCharacteristicsToAddressFamily (net_util.c): IPv4-only / IPv6-only /
    // else unspecified.
    let ipv4 = characteristics & IPV4;
    let ipv6 = characteristics & IPV6;
    let family_filter: Option<libc::c_int> = if ipv4 != 0 && ipv6 == 0 {
      Some(libc::AF_INET)
    } else if ipv4 == 0 && ipv6 != 0 {
      Some(libc::AF_INET6)
    } else {
      None // AF_UNSPEC
    };

    // getaddrinfo(host, NULL, {AI_CANONNAME, family}, &res).
    let c_host = match std::ffi::CString::new(host.as_str()) {
      Ok(s) => s,
      Err(_) => {
        self.pending_exception = Some(
          self.alloc_exception_msg("java/net/UnknownHostException", &host).0);
        return Ok(types::Slot::NONE);
      }
    };
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_flags = libc::AI_CANONNAME;
    hints.ai_family = family_filter.unwrap_or(libc::AF_UNSPEC);
    let mut res: *mut libc::addrinfo = std::ptr::null_mut();

    let rc = self.blocking_native(true, || unsafe { libc::getaddrinfo(c_host.as_ptr(), std::ptr::null(), &hints, &mut res) });

    if rc != 0 {
      // NET_ThrowByNameWithLastError formats "<host>: <gai_strerror(rc)>".
      let detail = unsafe {
        std::ffi::CStr::from_ptr(libc::gai_strerror(rc)).to_string_lossy().into_owned()
      };
      let msg = format!("{host}: {detail}");
      self.pending_exception = Some(
        self.alloc_exception_msg("java/net/UnknownHostException", &msg).0);
      return Ok(types::Slot::NONE);
    }

    // Walk the addrinfo list, de-duplicating by (family, raw addr bytes) exactly
    // as the C does, collecting v4 (u32 raw) and v6 ([16]byte + scope) addresses.
    enum Addr { V4([u8; 4]), V6([u8; 16], u32) }
    let mut addrs: Vec<Addr> = Vec::new();
    let mut cur = res;
    while !cur.is_null() {
      let ai = unsafe { &*cur };
      match ai.ai_family {
        libc::AF_INET => {
          let sa = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in) };
          // sin_addr is in network byte order; InetAddress wants the 4 raw bytes
          // in network order (a.b.c.d).
          let bytes = sa.sin_addr.s_addr.to_ne_bytes();
          if !addrs.iter().any(|a| matches!(a, Addr::V4(b) if *b == bytes)) {
            addrs.push(Addr::V4(bytes));
          }
        }
        libc::AF_INET6 => {
          let sa = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in6) };
          let bytes = sa.sin6_addr.s6_addr;
          let scope = sa.sin6_scope_id;
          if !addrs.iter().any(|a| matches!(a, Addr::V6(b, _) if *b == bytes)) {
            addrs.push(Addr::V6(bytes, scope));
          }
        }
        _ => {} // skip families we can't represent
      }
      cur = ai.ai_next;
    }
    unsafe { libc::freeaddrinfo(res); }

    if addrs.is_empty() {
      self.pending_exception = Some(
        self.alloc_exception_msg("java/net/UnknownHostException", &host).0);
      return Ok(types::Slot::NONE);
    }

    // Ordering (C): IPV6_FIRST → all v6 then v4; IPV4_FIRST → all v4 then v6;
    // else the resolver's system order (as returned by getaddrinfo). We only
    // reorder for the two explicit-preference cases; otherwise keep as-is.
    if characteristics & IPV6_FIRST != 0 {
      addrs.sort_by_key(|a| matches!(a, Addr::V4(_))); // v6 (false) first
    } else if characteristics & IPV4_FIRST != 0 {
      addrs.sort_by_key(|a| matches!(a, Addr::V6(_, _))); // v4 (false) first
    }

    // Build the InetAddress[] — construct each element via its Java constructor
    // so the object is initialized identically to the JDK path (holder fields,
    // hostName). Pin the growing array as a GC root across constructor calls.
    let n = addrs.len();
    let arr0 = vm!(self, heap).alloc_array("java/net/InetAddress", vec![], n)?;
    let arr_root = self.gc_root(arr0);

    for (i, a) in addrs.into_iter().enumerate() {
      // host string may have moved across a prior constructor's safepoints; the
      // ref is stable (interned strings don't move here), but re-alloc a fresh
      // hostName per element as the C sets host on each iaObj.
      let host_str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &host)?;
      let host_root = self.gc_root(host_str);

      let (class_name, ctor_desc, byte_bytes): (&str, &str, Vec<u8>) = match a {
        Addr::V4(b) => ("java/net/Inet4Address", "(Ljava/lang/String;[B)V", b.to_vec()),
        Addr::V6(b, _) => ("java/net/Inet6Address", "(Ljava/lang/String;[B)V", b.to_vec()),
      };

      // byte[] addr argument.
      let byte_slots: Vec<types::Slot> =
        byte_bytes.iter().map(|&x| types::Slot::int(x as i8 as i32)).collect();
      let byte_len = byte_slots.len();
      let byte_arr = vm!(self, heap).alloc_array("B", byte_slots, byte_len)?;
      let byte_root = self.gc_root(byte_arr);

      self.init_class(class_name)?;
      let obj0 = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), class_name)?;
      let obj_root = self.gc_root(obj0);

      let args = vec![
        types::Slot::obj_ref(obj_root.get()),
        types::Slot::obj_ref(host_root.get()),
        types::Slot::obj_ref(byte_root.get()),
      ];
      self.call_and_resolve_method(class_name, "<init>", ctor_desc, &args)?;
      if self.pending_exception.is_some() {
        return Ok(types::Slot::NONE);
      }

      if let Addr::V6(_, scope @ 1..) = a {
        // setInet6Address_scopeid
        let heap = vm!(self, heap);
        let holder = heap.get_obj_view(heap.get_obj_view(obj_root.get())?.get_field("holder6")?.as_ref())?;
        holder.put_field("scope_id", types::Slot::int(scope as i32))?;
        holder.put_field("scope_id_set", types::Slot::int((scope as i32 > 0) as i32))?;
      }

      // Store into the result array at index i.
      let arr = vm!(self, heap).get_array_view(arr_root.get())?;
      arr.set(i, types::Slot::obj_ref(obj_root.get()))?;
    }

    Ok(types::Slot::obj_ref(arr_root.get()))
  }

  pub fn exec_native_get_declared_fields0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // this (java/lang/Class)
    let [class_obj] = self.init_class_with("java/lang/reflect/Field", [args.recv().as_ref()])?;
    let public_only = args.params[0].as_int() != 0;

    // Primitives and void have no backing ClassFile and no declared fields;
    // HotSpot's getDeclaredFields0 returns an empty array. Resolving the inner
    // class would throw CNFE on the primitive name (e.g. "boolean"), which broke
    // Class serialization (ObjectStreamClass.getDefaultSerialFields).
    if self.class_obj_is_primitive(class_obj)? {
      let array_ref = vm!(self, heap).alloc_array("java/lang/reflect/Field", vec![], 0)?;
      return Ok(types::Slot::obj_ref(array_ref));
    }

    let class = vm!(self, heap)
      .get_class_from_class_obj( vm_mut!(self, class_loader), class_obj)?;

    let classname = class.get_name().to_owned();

    debug!("{}", classname);

    let fields = class
      .get_fields()
      .iter()
      .filter(|f| !public_only || f.is_public())
      .cloned()
      .collect::<Vec<_>>()
      .clone();


    let mut elements: Vec<types::Slot> = vec![];

    for field in &fields {
      let field_obj = vm!(self, heap)
        .alloc_reflect_field( vm_mut!(self, class_loader), &classname, field)?;

      elements.push(types::Slot::obj_ref(field_obj));
    }

    let array_ref = vm!(self, heap)
      .alloc_array("java/lang/reflect/Field", elements, 0)?;

    Ok(types::Slot::obj_ref(array_ref))
  }

  pub(crate) fn exec_native_array_newarray(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // java.lang.reflect.Array.newArray(Class componentType, int length).
    // 1:1 with HotSpot Reflection::reflect_new_array: null component → NPE;
    // negative length → NegativeArraySizeException; void component → IAE.
    let size_i = args.params[1].as_int(); // KEEP SIGNED — negative must throw, not
                                       // wrap to a huge usize (which panicked the
                                       // Vec allocator on Array.newInstance tests).
    let comp_type_slot = args.params[0]; // Ljava/lang/Class; (may be null)

    if comp_type_slot.is_null() {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(types::Slot::NONE);
    }
    if size_i < 0 {
      self.pending_exception = Some(
        self.alloc_exception_msg("java/lang/NegativeArraySizeException", &size_i.to_string()).0);
      return Ok(types::Slot::NONE);
    }
    let comp_type_ref = comp_type_slot.as_ref();
    let comp_type_classname = vm!(self, heap).mirror_name(comp_type_ref)?;

    // void[] is not a valid array type (HotSpot basic_type_mirror_to_arrayklass
    // throws IllegalArgumentException for T_VOID).
    if comp_type_classname == "V" || comp_type_classname == "void" {
      self.pending_exception = Some(self.alloc_exception("java/lang/IllegalArgumentException").0);
      return Ok(types::Slot::NONE);
    }

    if !self.check_array_allocation_length(size_i) { return Ok(types::Slot::NONE); }
    let array_ref = vm!(self, heap).alloc_array(comp_type_classname, vec![], size_i as usize)?;
    Ok(types::Slot::obj_ref(array_ref))
  }

  /// java.lang.reflect.Array.multiNewArray(Class componentType, int[] dims).
  /// Builds a `dims.len()`-dimensional array whose element type is
  /// `componentType`. Mirrors the `multianewarray` bytecode path: construct the
  /// array classname (one `[` per dimension + the component descriptor) and
  /// delegate to Heap::alloc_multiarray.
  /// Reference: openjdk Array.c Java_java_lang_reflect_Array_multiNewArray.
  pub(crate) fn exec_native_array_multinewarray(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // Stack (static native): [componentType: Class, dims: int[]]
    // 1:1 HotSpot Reflection::reflect_new_multi_array: null component or null
    // dims → NPE; empty/too-many dims → IllegalArgumentException; negative dim →
    // NegativeArraySizeException. (Use raw pops so null args don't error out of
    // the native as an InternalError — they must surface as catchable NPEs.)
    let dims_slot = args.params[1];
    let comp_slot = args.params[0];
    if comp_slot.is_null() || dims_slot.is_null() {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(types::Slot::NONE);
    }
    let dims_ref = dims_slot.as_ref();
    let comp_type_ref = comp_slot.as_ref();

    let comp_classname = vm!(self, heap).mirror_name(comp_type_ref)?;

    // Read the dimension sizes from the int[] argument.
    let dims_arr = vm!(self, heap).get_array_view(dims_ref)?;
    let ndims = dims_arr.len();
    if ndims == 0 || ndims > 255 {
      self.pending_exception = Some(
        self.alloc_exception_msg("java/lang/IllegalArgumentException", "wrong number of dimensions").0);
      return Ok(types::Slot::NONE);
    }
    let mut dims: Vec<usize> = Vec::with_capacity(ndims);
    for i in 0..ndims {
      let d = dims_arr.get(i)?.as_int();
      if d < 0 {
        self.pending_exception = Some(
          self.alloc_exception_msg("java/lang/NegativeArraySizeException", &d.to_string()).0);
        return Ok(types::Slot::NONE);
      }
      dims.push(d as usize);
    }
    if !self.check_multiarray_lengths(dims.iter().map(|&d| d as i32)) { return Ok(types::Slot::NONE); }

    // Component descriptor: primitives map to their JVM letter (int -> I);
    // reference types become Lname; — the array-classname convention
    // alloc_multiarray/get_array_element_class_name expect (one `[` per dim).
    // classname_to_descriptor handles refs but passes primitive names through
    // unchanged, so map primitives explicitly first.
    let comp_desc = match crate::utils::PrimitiveType::from_name(comp_classname) {
      Some(p) => p.descriptor().to_string(),
      None => crate::utils::classname_to_descriptor(comp_classname),
    };
    let mut array_classname = String::with_capacity(ndims + comp_desc.len());
    for _ in 0..ndims { array_classname.push('['); }
    array_classname.push_str(&comp_desc);

    let array_ref = vm!(self, heap).alloc_multiarray(&array_classname, &dims)?;
    Ok(types::Slot::obj_ref(array_ref))
  }

  /// Deflater.deflateBytesBytes(this, addr, inputArr, inputOff, inputLen,
  ///   outputArr, outputOff, outputLen, flush, params) -> long packed result.
  /// Reads the input byte[] slice, runs zlib deflate into a temp buffer, writes
  /// it into the output byte[], and pushes the packed read/written/finished.
  pub(crate) fn exec_zip_deflate_bytes_bytes(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    // Pop in reverse declaration order.
    let params = args.params[8].as_int();
    let flush = args.params[7].as_int();
    let output_len = args.params[6].as_int() as usize;
    let output_off = args.params[5].as_int() as usize;
    let output_ref = args.params[4].as_ref();
    let input_len = args.params[3].as_int() as usize;
    let input_off = args.params[2].as_int() as usize;
    let input_ref = args.params[1].as_ref();
    let addr = args.params[0].as_long();
    let _this = args.recv();

    let input = self.read_byte_array_slice(input_ref, input_off, input_len)?;
    let mut output = vec![0u8; output_len];
    let result = crate::native::zip::deflate(addr, &input, &mut output, flush, params)
      .ok_or_else(|| eyre!("Deflater: invalid stream handle {}", addr))?;
    let written = ((result >> 31) & 0x7fff_ffff) as usize;
    self.write_byte_array_slice(output_ref, output_off, &output[..written.min(output_len)])?;
    Ok(types::Slot::long(result))
  }

  /// Inflater.inflateBytesBytes(this, addr, inputArr, inputOff, inputLen,
  ///   outputArr, outputOff, outputLen) -> long packed result.
  /// Throws DataFormatException on malformed input.
  pub(crate) fn exec_zip_inflate_bytes_bytes(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let output_len = args.params[6].as_int() as usize;
    let output_off = args.params[5].as_int() as usize;
    let output_ref = args.params[4].as_ref();
    let input_len = args.params[3].as_int() as usize;
    let input_off = args.params[2].as_int() as usize;
    let input_ref = args.params[1].as_ref();
    let addr = args.params[0].as_long();
    let _this = args.recv();

    let input = self.read_byte_array_slice(input_ref, input_off, input_len)?;
    let mut output = vec![0u8; output_len];
    // Inflater passes no flush arg to the native (the JDK always lets zlib
    // decide); pass NO_FLUSH (0).
    match crate::native::zip::inflate(addr, &input, &mut output, 0) {
      Ok(result) => {
        let written = ((result >> 31) & 0x7fff_ffff) as usize;
        self.write_byte_array_slice(output_ref, output_off, &output[..written.min(output_len)])?;
        return Ok(types::Slot::long(result));
      }
      Err(crate::native::zip::InflateError::DataFormat) => {
        self.pending_exception = Some(
          self.alloc_exception_msg("java/util/zip/DataFormatException", "invalid compressed data").0);
      }
      Err(crate::native::zip::InflateError::BadHandle) => {
        return Err(eyre!("Inflater: invalid stream handle {}", addr));
      }
    }
    Ok(types::Slot::NONE)
  }

  /// Read `len` bytes from a Java `byte[]` at `off`.
  fn read_byte_array_slice(&mut self, arr_ref: ju4, off: usize, len: usize) -> Result<Vec<u8>> {
    if arr_ref == 0 || len == 0 { return Ok(Vec::new()); }
    let arr = vm!(self, heap).get_array_view(arr_ref)?;
    arr.bytes().get(off..off + len).map(|b| b.to_vec())
      .ok_or_else(|| eyre!("range {}..{} out of bounds for {}", off, off + len, arr))
  }

  /// Write `bytes` into a Java `byte[]` starting at `off`.
  fn write_byte_array_slice(&mut self, arr_ref: ju4, off: usize, bytes: &[u8]) -> Result<()> {
    if arr_ref == 0 || bytes.is_empty() { return Ok(()); }
    let mut arr = vm!(self, heap).get_array_view(arr_ref)?;
    let length = arr.bytes().len();
    arr.bytes_mut().get_mut(off..off + bytes.len())
      .ok_or_else(|| eyre!("range {}..{} out of bounds for length {length}", off, off + bytes.len()))?
      .copy_from_slice(bytes);
    Ok(())
  }

  pub fn exec_native_string_intern(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let str_ref = args.recv().as_ref(); // the string instance

    let value = vm!(self, heap).get_string(str_ref)?;
    // as of now every string is interned so this is "useless" but in the future
    // a selection of what to intern might be done
    // => therefore better play safe here
    let new_str_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &value)?;

    Ok(types::Slot::obj_ref(new_str_ref))
  }
}


/// The class library's full release ("25.0.2+10-69"), read from the JDK
/// `release` file (JAVA_RUNTIME_VERSION). HotSpot is built for one release;
/// jvmcraft runs whichever library JHOME/JMODS point at.
pub(crate) fn jdk_runtime_version(java_home: &str) -> Result<String> {
  std::fs::read_to_string(Path::new(java_home).join("release"))
    .ok()
    .and_then(|release| {
      release.lines().find_map(|l| {
        l.strip_prefix("JAVA_RUNTIME_VERSION=").map(|v| v.trim_matches('"').to_string())
      })
    })
    .ok_or_else(|| eyre!(errors::InternalError::General(format!(
      "cannot read JAVA_RUNTIME_VERSION from {}/release (JHOME must point at a JDK home)",
      java_home
    ))))
}

/// DEFAULT_LIBPATH of os_linux.cpp, behind SYS_EXT_DIR.
const DEFAULT_LIBRARY_PATH: &str = "/usr/java/packages/lib:/usr/lib64:/lib64:/lib:/usr/lib";

/// user.name and user.home (java_props_md.c): of the user database, or else the environment.
fn user_name_and_home() -> (String, String) {
  // SAFETY: the VM starts with one thread, so nobody else calls getpwuid.
  let entry = unsafe { libc::getpwuid(libc::getuid()).as_ref() };
  let text = |s: *const libc::c_char| unsafe { std::ffi::CStr::from_ptr(s) }.to_string_lossy().into_owned();
  let name = entry.map_or("?".to_owned(), |e| text(e.pw_name));
  let home = entry.map(|e| text(e.pw_dir)).filter(|home| home.len() > 1)
    .or_else(|| std::env::var("HOME").ok().filter(|home| !home.is_empty()));
  (name, home.unwrap_or("?".to_owned()))
}

/// os.version: uname -r
fn os_release() -> String {
  let mut name: libc::utsname = unsafe { std::mem::zeroed() };
  // SAFETY: it fills the fields, with a zero behind each.
  unsafe {
    libc::uname(&mut name);
    std::ffi::CStr::from_ptr(name.release.as_ptr()).to_string_lossy().into_owned()
  }
}

/// Feature number of a version string ("25.0.2+10-69" -> 25).
pub(crate) fn jdk_feature_version(version: &str) -> u32 {
  version.split(|c: char| !c.is_ascii_digit()).next().and_then(|f| f.parse().ok()).unwrap_or(0)
}

/// HotSpot JVM_CLASSFILE_MAJOR_VERSION for the class library in use:
/// DEFAULT_VERSION_CLASSFILE_MAJOR = feature + 44 (make/conf/version-numbers.conf).
pub(crate) fn jvm_classfile_major_version() -> Result<u32> {
  Ok(jdk_feature_version(&jdk_runtime_version(java_home())?) + 44)
}

/// Klass::external_name: binary name with '.' separators ("[Ljava.lang.String;" for arrays).
fn external_name(name: &str) -> String { name.replace('/', ".") }

/// type2name_tab[element_type()] of a primitive array klass ("[I" → "int").
fn type_name(k: &crate::class_loader::class_file::ClassFile) -> &'static str {
  match k.get_name().as_bytes().get(1) {
    Some(b'Z') => "boolean", Some(b'C') => "char", Some(b'F') => "float", Some(b'D') => "double",
    Some(b'B') => "byte", Some(b'S') => "short", Some(b'I') => "int", Some(b'J') => "long",
    _ => "object",
  }
}
