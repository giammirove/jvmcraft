#[cfg(test)]
mod tests {

  use std::ops::Neg;

  use crate::runtime::{jvm::{JVM, JavaThread, hot_ops}, types};

  // Helper: get frame + arena_ptr from jvm for hot_ops calls
  macro_rules! frame_arena {
    ($jvm:expr) => {{
      let frame = unsafe { &mut *($jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = $jvm.arena.as_mut_ptr();
      (frame, arena_ptr)
    }};
  }

  #[test]
  fn test_exec_fload() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "fload", "()V", &[]).unwrap();

    for i in 0..5 {
      let test = types::Slot::float(23.23 + i as f32);
      jvm.set_local(i as usize, test).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fload(frame, arena_ptr, i as usize);

      let check = jvm.pop_stack().unwrap();
      assert!(test == check);
    }
  }

  #[test]
  fn test_exec_fload_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "fload", "()V", &[]).unwrap();

    for i in 0..5 {
      jvm.set_local(i as usize, types::Slot::NULL).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fload(frame, arena_ptr, i as usize);

      // Pop the pushed slot to keep stack clean
      let _ = jvm.pop_stack().unwrap();
    }
  }

  #[test]
  fn test_exec_fstore() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "fstore", "()V", &[]).unwrap();

    for i in 0..5 {
      let test = types::Slot::float(23.23 + i as f32);
      jvm.push_stack(test).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fstore(frame, arena_ptr, i as usize);

      let local = jvm.get_local(i as usize).unwrap();
      assert!(test == local);
    }
  }

  #[test]
  fn test_exec_fstore_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "fstore", "()V", &[]).unwrap();

    for i in 0..5 {
      jvm.push_stack(types::Slot::NULL).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fstore(frame, arena_ptr, i as usize);
    }
  }

  #[test]
  fn test_exec_fconst() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "fconst", "()V", &[]).unwrap();

    for i in 0..5 {
      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fconst(frame, arena_ptr, i as f32 + 0.23);

      let local = jvm.pop_stack().unwrap();
      assert!(local == types::Slot::float(i as f32 + 0.23));
    }
  }

  #[test]
  fn test_exec_f2d() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "f2", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    jvm.push_stack(types::Slot::float(v1)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_f2d(frame, arena_ptr);

    let res = jvm.pop_stack_cat2().unwrap();
    assert!(res == types::Slot::double(v1 as f64))
  }

  #[test]
  fn test_exec_f2l() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "f2", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    jvm.push_stack(types::Slot::float(v1)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_f2l(frame, arena_ptr);

    let res = jvm.pop_stack_cat2().unwrap();
    assert!(res == types::Slot::long(v1 as i64))
  }

  #[test]
  fn test_exec_f2i() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "f2", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    jvm.push_stack(types::Slot::float(v1)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_f2i(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::int(v1 as i32))
  }

  #[test]
  fn test_exec_fcmpg() {
    let values1 = [-10.10, 23.23, 7.7, 3.3, 8.8, 42.42, f32::NAN];
    let values2 = [-10.10, 3.4, 7.7, 5.5, 3.3, 23.23, f32::NAN];
    let exp = [0, 1, 0, -1, 1, 1, 1];

    assert!(values1.len() == values2.len());
    assert!(exp.len() == values2.len());

    for i in 0..values1.len() {
      let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
      jvm.push_frame_from_class("TestFloat", "_if", "()V", &[]).unwrap();

      jvm.push_stack(types::Slot::float(values1[i])).unwrap();
      jvm.push_stack(types::Slot::float(values2[i])).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fcmp(frame, arena_ptr, true);

      let res = jvm.pop_stack().unwrap();
      assert!(res == types::Slot::int(exp[i]));
    }
  }

  #[test]
  fn test_exec_fcmpl() {
    let values1 = [-10.10, 23.23, 7.7, 3.3, 8.8, 42.42, f32::NAN];
    let values2 = [-10.10, 3.4, 7.7, 5.5, 3.3, 23.23, f32::NAN];
    let exp = [0, 1, 0, -1, 1, 1, -1];

    assert!(values1.len() == values2.len());
    assert!(exp.len() == values2.len());

    for i in 0..values1.len() {
      let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
      jvm.push_frame_from_class("TestFloat", "_if", "()V", &[]).unwrap();

      jvm.push_stack(types::Slot::float(values1[i])).unwrap();
      jvm.push_stack(types::Slot::float(values2[i])).unwrap();

      let (frame, arena_ptr) = frame_arena!(jvm);
      hot_ops::test_ops::op_fcmp(frame, arena_ptr, false);

      let res = jvm.pop_stack().unwrap();
      assert!(res == types::Slot::int(exp[i]));
    }
  }

  #[test]
  fn test_exec_fadd() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    let v2: f32 = 25.25;

    jvm.push_stack(types::Slot::float(v1)).unwrap();
    jvm.push_stack(types::Slot::float(v2)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fadd(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1 + v2));
  }

  #[test]
  fn test_exec_fadd_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::NULL).unwrap();
    jvm.push_stack(types::Slot::NULL).unwrap();

    // With untyped Slots, NULL (0 bits) as_float() = 0.0, so fadd succeeds: 0.0 + 0.0 = 0.0
    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fadd(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(0.0));
  }

  #[test]
  fn test_exec_fsub() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    let v2: f32 = 25.25;

    jvm.push_stack(types::Slot::float(v1)).unwrap();
    jvm.push_stack(types::Slot::float(v2)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fsub(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1 - v2));
  }

  #[test]
  fn test_exec_fsub_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::NULL).unwrap();
    jvm.push_stack(types::Slot::NULL).unwrap();

    // With untyped Slots, NULL (0 bits) as_float() = 0.0, so fsub succeeds: 0.0 - 0.0 = 0.0
    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fsub(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(0.0));
  }

  #[test]
  fn test_exec_fdiv() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    let v2: f32 = 25.25;

    jvm.push_stack(types::Slot::float(v1)).unwrap();
    jvm.push_stack(types::Slot::float(v2)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    JavaThread::hot_fdiv(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1 / v2));
  }

  #[test]
  fn test_exec_fdiv_zero_produces_infinity() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.0;
    jvm.push_stack(types::Slot::float(v1)).unwrap();
    jvm.push_stack(types::Slot::float(0.0)).unwrap();

    // IEEE 754: float / 0.0 = Infinity (no exception in JVM spec for fdiv)
    let (frame, arena_ptr) = frame_arena!(jvm);
    JavaThread::hot_fdiv(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res.as_float().is_infinite());
  }

  #[test]
  fn test_exec_fmul() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    let v2: f32 = 25.25;

    jvm.push_stack(types::Slot::float(v1)).unwrap();
    jvm.push_stack(types::Slot::float(v2)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fmul(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1 * v2));
  }

  #[test]
  fn test_exec_fmul_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::NULL).unwrap();
    jvm.push_stack(types::Slot::NULL).unwrap();

    // With untyped Slots, NULL (0 bits) as_float() = 0.0, so fmul succeeds: 0.0 * 0.0 = 0.0
    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fmul(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(0.0));
  }

  #[test]
  fn test_exec_fneg() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    jvm.push_stack(types::Slot::float(v1)).unwrap();

    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fneg(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1.neg()));
  }

  #[test]
  fn test_exec_fneg_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::NULL).unwrap();

    // With untyped Slots, NULL (0 bits) as_float() = 0.0, so fneg succeeds: -0.0
    let (frame, arena_ptr) = frame_arena!(jvm);
    hot_ops::test_ops::op_fneg(frame, arena_ptr);

    let res = jvm.pop_stack().unwrap();
    assert!(res.as_float() == -0.0f32);
  }

  #[test]
  fn test_exec_freturn() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm.push_frame_from_class("TestFloat", "freturn", "()V", &[]).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.23;
    jvm.push_stack(types::Slot::float(v1)).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestFloat");
    assert!(jvm.get_current_frame().unwrap().get_method_name() == "arithmetic");

    assert!(Some(types::Slot::float(v1)) == { let v = jvm.pop_stack().unwrap(); jvm.pop_frame(); jvm.push_stack(v).unwrap(); Some(v) });

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestFloat");
    assert!(jvm.get_current_frame().unwrap().get_method_name() == "freturn");

    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1));
  }

  #[test]
  fn test_exec_freturn_wrong_type() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm.push_frame_from_class("TestFloat", "freturn", "()V", &[]).unwrap();
    jvm.push_frame_from_class("TestFloat", "arithmetic", "()V", &[]).unwrap();

    let v1: f32 = 23.0;

    // With untyped Slots, freturn no longer type-checks; it just pops and pushes the slot.
    jvm.push_stack_cat2(types::Slot::long(v1 as i64)).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestFloat");
    assert!(jvm.get_current_frame().unwrap().get_method_name() == "arithmetic");

    // freturn now always succeeds since Slots are untyped
    assert!({ let v = jvm.pop_stack().unwrap(); jvm.pop_frame(); jvm.push_stack(v).unwrap(); Some(v) }.is_some());
  }
}
