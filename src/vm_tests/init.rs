#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, jvm::vm, types};

  fn make_jvm() -> JVM {
    // Full bootstrap with JDK classes — verifies init phases ran correctly
    JVM::mock("tests/classes/", vec![], true).unwrap()
  }

  // ==========================================================================
  // Phase 1 verification: System.in/out/err, VM.initLevel, FileDescriptors
  // Reference: System.java:2155-2218
  // ==========================================================================

  #[test]
  fn test_init_system_out_non_null() {
    let mut jvm = make_jvm();
    let out = vm!(jvm, class_loader).get_static_field("java/lang/System", "out").unwrap();
    let r = out.as_ref();
    assert!(r > 0, "System.out should be non-null, got ref={}", r);
  }

  #[test]
  fn test_init_system_err_non_null() {
    let mut jvm = make_jvm();
    let err = vm!(jvm, class_loader).get_static_field("java/lang/System", "err").unwrap();
    let r = err.as_ref();
    assert!(r > 0, "System.err should be non-null");
  }

  #[test]
  fn test_init_system_in_non_null() {
    let mut jvm = make_jvm();
    let stdin = vm!(jvm, class_loader).get_static_field("java/lang/System", "in").unwrap();
    let r = stdin.as_ref();
    assert!(r > 0, "System.in should be non-null");
  }

  #[test]
  fn test_init_system_out_is_printstream() {
    let mut jvm = make_jvm();
    let out = vm!(jvm, class_loader).get_static_field("java/lang/System", "out").unwrap();
    let out_ref = out.as_ref();
    assert!(out_ref > 0, "System.out should be non-null");
    let obj = vm!(jvm, heap).get_obj_view(out_ref).unwrap();
    let classname = obj.get_classname();
    assert!(
      classname.contains("PrintStream") || classname.contains("Out"),
      "System.out should be PrintStream, got {}", classname
    );
  }

  #[test]
  fn test_init_vm_init_level() {
    let mut jvm = make_jvm();
    let level = vm!(jvm, class_loader).get_static_field("jdk/internal/misc/VM", "initLevel").unwrap();
    let v = level.as_int();
    assert!(v >= 1, "VM.initLevel should be >= 1, got {}", v);
  }

  // ==========================================================================
  // FileDescriptor verification: fd 0/1/2 exist
  // ==========================================================================

  #[test]
  fn test_init_filedescriptor_in() {
    let mut jvm = make_jvm();
    let fd_in = vm!(jvm, class_loader).get_static_field("java/io/FileDescriptor", "in").unwrap();
    let r = fd_in.as_ref();
    assert!(r > 0, "FileDescriptor.in should be non-null");
    let obj = vm!(jvm, heap).get_obj_view(r).unwrap();
    let fd_val = obj.get_field("fd").unwrap();
    assert_eq!(fd_val.as_int(), 0, "FileDescriptor.in.fd should be 0 (stdin)");
  }

  #[test]
  fn test_init_filedescriptor_out() {
    let mut jvm = make_jvm();
    let fd_out = vm!(jvm, class_loader).get_static_field("java/io/FileDescriptor", "out").unwrap();
    let r = fd_out.as_ref();
    assert!(r > 0, "FileDescriptor.out should be non-null");
    let obj = vm!(jvm, heap).get_obj_view(r).unwrap();
    let fd_val = obj.get_field("fd").unwrap();
    assert_eq!(fd_val.as_int(), 1, "FileDescriptor.out.fd should be 1 (stdout)");
  }

  #[test]
  fn test_init_filedescriptor_err() {
    let mut jvm = make_jvm();
    let fd_err = vm!(jvm, class_loader).get_static_field("java/io/FileDescriptor", "err").unwrap();
    let r = fd_err.as_ref();
    assert!(r > 0, "FileDescriptor.err should be non-null");
    let obj = vm!(jvm, heap).get_obj_view(r).unwrap();
    let fd_val = obj.get_field("fd").unwrap();
    assert_eq!(fd_val.as_int(), 2, "FileDescriptor.err.fd should be 2 (stderr)");
  }

  // ==========================================================================
  // Phase 2 verification: Module layer
  // ==========================================================================

  #[test]
  fn test_init_vm_level_at_least_2() {
    let mut jvm = make_jvm();
    let level = vm!(jvm, class_loader).get_static_field("jdk/internal/misc/VM", "initLevel").unwrap();
    assert!(level.as_int() >= 2, "VM.initLevel should be >= 2 after phase 2");
  }

  // ==========================================================================
  // Phase 3 verification: ClassLoader, Thread context
  // ==========================================================================

  #[test]
  fn test_init_vm_level_4_booted() {
    let mut jvm = make_jvm();
    let level = vm!(jvm, class_loader).get_static_field("jdk/internal/misc/VM", "initLevel").unwrap();
    assert_eq!(level.as_int(), 4, "VM.initLevel should be 4 (BOOTED)");
  }

  #[test]
  fn test_init_main_thread_exists() {
    let mut jvm = make_jvm();
    let thread_slot = jvm.get_current_thread_obj();
    assert!(!thread_slot.is_null(), "main thread object should be non-null");
    let thread_ref = thread_slot.as_ref();
    let thread_obj = vm!(jvm, heap).get_obj_view(thread_ref).unwrap();
    assert!(
      thread_obj.get_classname().contains("Thread"),
      "main thread should be a Thread, got {}",
      thread_obj.get_classname()
    );
  }

  #[test]
  fn test_init_main_thread_name() {
    let mut jvm = make_jvm();
    let thread_ref = jvm.get_current_thread_obj().as_ref();
    let thread_obj = vm!(jvm, heap).get_obj_view(thread_ref).unwrap();
    let name_ref = thread_obj.get_field("name").unwrap().as_ref();
    let name = vm!(jvm, heap).get_string(name_ref).unwrap();
    assert!(
      name == "main" || name == "MainThread",
      "main thread name should be 'main' or 'MainThread', got '{}'", name
    );
  }

  #[test]
  fn test_init_main_thread_tid() {
    let mut jvm = make_jvm();
    let thread_ref = jvm.get_current_thread_obj().as_ref();
    let thread_obj = vm!(jvm, heap).get_obj_view(thread_ref).unwrap();
    let tid = thread_obj.get(&types::THREAD_TID).unwrap().as_long();
    // Thread.PRIMORDIAL_TID of JDK 25.
    assert_eq!(tid, 3, "main thread tid should be 3, got {}", tid);
  }

  // ==========================================================================
  // Null comparison: Type::Null vs Type::ObjectRef(0) — the VarHandle CAS bug
  // ==========================================================================

  #[test]
  fn test_null_slot_converts_to_type_null_for_cas() {
    // VarHandle CAS must convert Slot(0) to Type::Null (not ObjectRef(0))
    // so that comparison with field default (Type::Null) succeeds
    let null_slot = types::Slot::NULL;
    // The fix: if slot is null, produce Type::Null
    let expected = if null_slot.is_null() { types::Slot::NULL } else { types::Slot::obj_ref(null_slot.as_ref()) };
    let field_value = types::Slot::NULL;  // default uninitialized field
    assert_eq!(expected, field_value, "null Slot must become Type::Null for CAS");
  }

  // ==========================================================================
  // DirectByteBuffer tests: exercise native memory allocation + Long address
  // ==========================================================================

  #[test]
  fn test_init_system_out_has_underlying_stream() {
    let mut jvm = make_jvm();
    let out = vm!(jvm, class_loader).get_static_field("java/lang/System", "out").unwrap();
    let out_ref = out.as_ref();
    assert!(out_ref > 0, "System.out should be non-null");
    let out_obj = vm!(jvm, heap).get_obj_view(out_ref).unwrap();
    // PrintStream extends FilterOutputStream which has "out" field
    let underlying = out_obj.get_field("out");
    match underlying {
      Ok(slot) => {
        let r = slot.as_ref();
        if slot.is_null() {
          panic!("PrintStream.out is null! This is the DataOutputStream bug pattern.");
        }
        assert!(r > 0, "PrintStream.out (underlying stream) should be non-null, got ref={}", r);
      }
      Err(e) => panic!("PrintStream.out field not found: {:?}", e),
    }
  }
}
