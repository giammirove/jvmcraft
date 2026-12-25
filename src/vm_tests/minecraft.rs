//! With the classes of the Minecraft 1.21.4 server (scripts/setup-minecraft-tests.sh).

#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, jvm::vm, types};

  fn init_logging() {
    let _ = env_logger::builder().is_test(true).try_init();
  }

  fn make_minecraft_jvm() -> JVM {
    init_logging();
    JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap()
  }

  #[test]
  fn test_minecraft_czh_clinit() {
    let mut jvm = make_minecraft_jvm();
    jvm.push_frame_from_class("net/minecraft/server/Main", "main", "([Ljava/lang/String;)V", &[types::Slot::NULL]).unwrap();
    // The actual failing class is ayi (reached through czh → bwl → ... → ayi)
    let r = jvm.call_and_resolve_method("ayi", "<clinit>", "()V", &[]);
    assert!(r.is_ok(), "ayi.<clinit> failed: {:?}", r.err());
  }

  #[test]
  fn test_minecraft_option_parser_parse() {
    let mut jvm = make_minecraft_jvm();
    jvm.push_frame_from_class("net/minecraft/server/Main", "main", "([Ljava/lang/String;)V", &[types::Slot::NULL]).unwrap();
    let r = jvm.call_and_resolve_method("TestOptionParser2", "testParseEmpty", "()I", &[]);
    match &r {
      Err(e) => {
        let err_str = format!("{}", e);
        eprintln!("[ERR] {}", err_str);
        // Try ref=NNNN
        if let Some(start) = err_str.find("ref=") {
          let rest = &err_str[start+4..];
          if let Some(end) = rest.find(')') {
            if let Ok(ref_num) = rest[..end].parse::<u64>() {
              eprintln!("[EXCEPTION] class={} ref={}", vm!(jvm, heap).classname_of(ref_num), ref_num);
              if let Ok(obj_inst) = vm!(jvm, heap).get_obj_view(ref_num) {
                if let Ok(msg_slot) = obj_inst.get(&types::THROWABLE_MESSAGE) {
                  let msg_ref = msg_slot.as_ref();
                  if msg_ref != 0 {
                    if let Ok(msg) = vm!(jvm, heap).get_string(msg_ref) {
                      eprintln!("[EXCEPTION] message={}", msg);
                    }
                  }
                }
              }
            }
          }
        }
        panic!("testParseEmpty failed: {}", err_str);
      }
      Ok(v) => assert_eq!(*v, types::Slot::int(0)),
    }
  }

  // ==========================================================================
  // JNA Option C: Native.load throws UnsatisfiedLinkError instead of returning
  // null / NPEing. See README "Missing Java functionality".
  // Test fixture: tests/classes/TestJnaLoadFails.java (also copied to
  // local/minecraft/server_classes/ since DummyLib extends com.sun.jna.Library
  // which lives there).
  // ==========================================================================

  /// Native.load("missing", LibIface.class) must throw UnsatisfiedLinkError
  /// (the standard "missing native lib" exception), not NPE / InternalError.
  /// This is what real JVM with working JNA throws when the named library
  /// isn't on the path; libraries that use JNA for optional native features
  /// catch UnsatisfiedLinkError to fall back to a software-only path.
  #[test]
  fn test_jna_load_throws_unsatisfied_link_error() {
    let mut jvm = make_minecraft_jvm();
    jvm.push_frame_from_class("net/minecraft/server/Main", "main",
        "([Ljava/lang/String;)V", &[types::Slot::NULL]).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestJnaLoadFails", "testLoadThrowsUnsatisfiedLinkError", "()I", &[]).unwrap();
    let v = r.as_int();
    assert_eq!(v, 1,
      "Native.load on missing library must throw UnsatisfiedLinkError \
       (got code={}: 2=load returned non-null, 3=other Throwable [the bug])", v);
  }

  /// User code following the standard pattern (try Native.load → catch
  /// UnsatisfiedLinkError → fall back) should work on jvmcraft. This is what
  /// oshi-equivalent code paths look like; our intercept restoring this
  /// pattern is the whole point of Option C.
  #[test]
  fn test_jna_user_code_can_catch_and_fallback() {
    let mut jvm = make_minecraft_jvm();
    jvm.push_frame_from_class("net/minecraft/server/Main", "main",
        "([Ljava/lang/String;)V", &[types::Slot::NULL]).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestJnaLoadFails", "testCatchAndFallback", "()I", &[]).unwrap();
    let v = r.as_int();
    assert_eq!(v, 1,
      "User code must be able to catch UnsatisfiedLinkError from Native.load \
       and run fallback (got code={}: 2=load succeeded, 3=different Throwable)", v);
  }

  // -----------------------------------------------------------------
  // Live Minecraft-class reproducer. Loads fbd, fbv, fbs, jn, jn$a,
  // and the entire Mojang VoxelShape closure from local/minecraft/server_classes/
  // and drives Shapes.box(...) → fbd.a(direction.getAxis()) — the exact
  // bytecode path that NPEs in Blocks.<clinit>. If the bug is local to
  // the (caller_class, IC entry, vtable layout) shape that only the real
  // server classes produce, this test reproduces it; if not, we've
  // narrowed the search further.
  // -----------------------------------------------------------------
  #[test]
  fn test_mc_array_voxel_shape_repro() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "reproduce", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "TestMcArrayVoxelShape.reproduce returned code {} \
       (3 = NPE = Minecraft fbd.a:42 bug; 2 = null DoubleList; 4 = other)",
      r.as_int());
  }

  /// Direct unit test of the `fbk.c(jn$a)` consistency invariant.
  /// Constructs an `fbe(7, 11, 13)` (a concrete `fbk` subclass with
  /// instance fields a=7, b=11, c=13) and calls `c(axis)` for all 6
  /// Direction constants. The 3 distinct returned values must be a
  /// permutation of {7, 11, 13}. If our JVM mishandles invokevirtual
  /// on per-constant enum subclasses (jn$a$1/$2/$3) or fbk's instance
  /// fields, the values won't match {7, 11, 13}.
  #[test]
  fn test_mc_fbk_axis_consistency() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "testFbkAxisConsistency", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testFbkAxisConsistency returned code {} \
       (2/3/4 = c(X/Y/Z) wrong; 5 = Throwable)", r.as_int());
  }

  /// End-to-end test of the failing Minecraft path: VoxelShape.min/max
  /// over each axis, exercising fbv.a:144 → ayz.a → fbv.a:62 →
  /// DoubleArrayList.getDouble. Code 3 means IndexOutOfBoundsException —
  /// the EXACT Minecraft Blocks.<clinit> failure reproduced locally.
  /// Primed binary-search test — runs unrelated lambdas first to bootstrap
  /// MH/lambda machinery, then hammers fbv.a(jn$a, double):I in a tight
  /// loop. The Minecraft trace shows the bug fires from the 2nd invocation
  /// onward (corrupted captured axis), so calling it many times after MH
  /// is warm should reproduce — IF the bug is purely call-count-dependent.
  #[test]
  fn test_mc_shape_binary_search_primed() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "testShapeBinarySearchPrimed", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testShapeBinarySearchPrimed returned code {} \
       (2 = IOOB = THE bug; 3 = sentinel; 4 = other)", r.as_int());
  }

  /// Direct call to fbv.a(jn$a, double):I — the failing binary-search
  /// method (line 144 outer in fbv.java). Bypasses fbv.a(jn) which
  /// requires MethodHandleNatives bootstrap.
  #[test]
  fn test_mc_shape_binary_search_direct() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "testShapeBinarySearchDirect", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testShapeBinarySearchDirect returned code {} \
       (3 = IndexOutOfBoundsException = THE bug; 2 = sentinel; 4 = other)",
      r.as_int());
  }

  /// THE direct reproduction of the failing Blocks.<clinit> path:
  /// `shape.a(direction)` for each of the 6 directions. Internally
  /// triggers fbv.a:190 → fbv.b:209 → ... → fbv.a:62 →
  /// DoubleArrayList.getDouble. Code 3 means the bug fires.
  #[test]
  fn test_mc_shape_rotate_by_direction() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "testShapeRotateByDirection", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testShapeRotateByDirection returned code {} \
       (3 = IndexOutOfBoundsException = THE Minecraft bug; \
        2 = null shape; 4 = other Throwable)", r.as_int());
  }

  #[test]
  fn test_mc_shape_binary_search() {
    let mut jvm = JVM::mock("local/minecraft/server_classes/", vec![], true).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestMcArrayVoxelShape", "testShapeBinarySearch", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testShapeBinarySearch returned code {} \
       (3 = IndexOutOfBoundsException = Minecraft Blocks.<clinit> bug; \
        2 = NaN/Infinity; 4 = other Throwable)", r.as_int());
  }
}
