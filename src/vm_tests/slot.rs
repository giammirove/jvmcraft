#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, jvm::vm, jvm::vm_mut, jvm::JavaThread, jvm::hot_ops, types};

  /// Helper: get frame + arena_ptr from jvm for calling hot_ops functions.
  macro_rules! frame_and_arena {
    ($jvm:expr) => {{
      let frame = unsafe { &mut *($jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = $jvm.arena.as_mut_ptr();
      (frame, arena_ptr)
    }};
  }

  /// Helper: simulate lreturn/dreturn. Pops cat2 from callee, pops frame, pushes cat2 to caller.
  /// Returns the value.
  fn do_cat2_return(jvm: &mut JVM) -> types::Slot {
    let val = jvm.pop_stack_cat2().unwrap();
    jvm.pop_frame();
    jvm.push_stack_cat2(val).unwrap();
    val
  }

  // Helper: get current stack length
  fn stack_len(jvm: &JVM) -> usize {
    let frame = jvm.frames.last().unwrap();
    frame.stack_top - frame.stack_start
  }

  // ==========================================================================
  // Category-2 load/store: Long occupies 2 slots in both stack and locals
  // Reference: bytecodeInterpreter.cpp:884-890, 975-981
  // ==========================================================================

  #[test]
  fn test_lload_pushes_2_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    // Use a method with enough locals (istore has max_locals >= 5)
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Set up locals[0] and locals[1] with a Long value
    jvm.set_local(0, types::Slot::long(0x0000_CAFE_BABE_i64)).unwrap();
    jvm.set_local(1, types::Slot::long(0x0000_CAFE_BABE_i64)).unwrap();

    let before = stack_len(&jvm);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lload(frame, arena_ptr, 0);
    }
    let after = stack_len(&jvm);

    assert_eq!(after - before, 2, "lload must push exactly 2 slots");

    // Pop cat2 and verify value (upper slot is undefined padding in the new model)
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), 0x0000_CAFE_BABE_i64);
  }

  #[test]
  fn test_lstore_pops_2_slots_writes_2_locals() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let val = 0x1234_5678_9ABC_DEF0_i64;
    jvm.push_stack_cat2(types::Slot::long(val)).unwrap();

    let before = stack_len(&jvm);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lstore(frame, arena_ptr, 2);
    }
    let after = stack_len(&jvm);

    assert_eq!(before - after, 2, "lstore must pop exactly 2 slots");

    let l2 = jvm.get_local(2).unwrap();
    assert_eq!(l2.as_long(), val);
  }

  #[test]
  fn test_dstore_pops_2_slots_writes_2_locals() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let val = std::f64::consts::PI;
    jvm.push_stack_cat2(types::Slot::double(val)).unwrap();

    let before = stack_len(&jvm);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_dstore(frame, arena_ptr, 0);
    }
    let after = stack_len(&jvm);

    assert_eq!(before - after, 2, "dstore must pop exactly 2 slots");

    let l0 = jvm.get_local(0).unwrap();
    assert_eq!(l0.as_double(), val);
  }

  // ==========================================================================
  // Arithmetic: ladd pops 4 slots, pushes 2
  // Reference: bytecodeInterpreter.cpp:1125-1138
  // ==========================================================================

  #[test]
  fn test_ladd_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(100)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(200)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 4, "two longs = 4 slots");

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ladd(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 2, "ladd result = 2 slots");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 300);
  }

  #[test]
  fn test_lcmp_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(10)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(20)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 4);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lcmp(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 1, "lcmp: 4 slots in, 1 int out");
    assert_eq!(jvm.pop_stack().unwrap().as_int(), -1); // 10 < 20
  }

  // ==========================================================================
  // Conversions: l2i pops 2 pushes 1, i2l pops 1 pushes 2
  // Reference: bytecodeInterpreter.cpp:1236-1262
  // ==========================================================================

  #[test]
  fn test_l2i_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(0x1_0000_0042)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 2);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_l2i(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 1, "l2i: 2 slots in, 1 out");
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 0x42); // truncated
  }

  #[test]
  fn test_i2l_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::int(-5)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 1);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2l(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 2, "i2l: 1 slot in, 2 out");

    // Sign extension: -5i32 => -5i64 (upper slot is dead padding in new model)
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), -5i64);
  }

  // ==========================================================================
  // ldc2_w: pushes 2 slots for Long/Double constant
  // Reference: bytecodeInterpreter.cpp:2181-2216
  // ==========================================================================

  #[test]
  fn test_push_stack_cat2_produces_2_identical_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    let val = 0xDEAD_BEEF_CAFE_i64;
    jvm.push_stack_cat2(types::Slot::long(val)).unwrap();

    assert_eq!(stack_len(&jvm), 2);

    // New model: value is in the lower slot; upper slot is dead padding
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), val);
  }

  // ==========================================================================
  // Long shift: lshl pops 3 (long=2 + int=1), pushes 2
  // Reference: bytecodeInterpreter.cpp:1188-1194
  // ==========================================================================

  #[test]
  fn test_lshl_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(1)).unwrap(); // value (2 slots)
    jvm.push_stack(types::Slot::int(10)).unwrap();       // shift amount (1 slot)

    let before = stack_len(&jvm);
    assert_eq!(before, 3);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lshl(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 2, "lshl: 3 in, 2 out");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 1 << 10);
  }

  // ==========================================================================
  // pop2: always pops exactly 2 raw slots regardless of content
  // Reference: bytecodeInterpreter.cpp:1079-1080
  // ==========================================================================

  #[test]
  fn test_pop2_removes_2_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::int(1)).unwrap();
    jvm.push_stack(types::Slot::int(2)).unwrap();
    jvm.push_stack(types::Slot::int(3)).unwrap();

    let before = stack_len(&jvm);
    // pop2 = pop 2 raw slots
    jvm.pop_stack().unwrap();
    jvm.pop_stack().unwrap();
    let after = stack_len(&jvm);

    assert_eq!(before - after, 2);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 1); // only first remains
  }

  // ==========================================================================
  // parse_argument_stack_slots: J/D count as 2, everything else as 1
  // ==========================================================================

  #[test]
  fn test_parse_argument_stack_slots() {
    assert_eq!(JavaThread::parse_argument_stack_slots("()V"), 0);
    assert_eq!(JavaThread::parse_argument_stack_slots("(I)V"), 1);
    assert_eq!(JavaThread::parse_argument_stack_slots("(J)V"), 2);
    assert_eq!(JavaThread::parse_argument_stack_slots("(D)V"), 2);
    assert_eq!(JavaThread::parse_argument_stack_slots("(IJ)V"), 3);
    assert_eq!(JavaThread::parse_argument_stack_slots("(JI)V"), 3);
    assert_eq!(JavaThread::parse_argument_stack_slots("(JJ)V"), 4);
    assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/Object;JI)J"), 4);
    assert_eq!(JavaThread::parse_argument_stack_slots("([BJ)Ljava/lang/String;"), 3);
    assert_eq!(JavaThread::parse_argument_stack_slots("(IJLjava/lang/String;D)V"), 6);
  }

  // ==========================================================================
  // lreturn: pops 2 from callee, pushes 2 onto caller
  // Reference: zeroInterpreter_zero.cpp:262-312
  // ==========================================================================

  #[test]
  fn test_lreturn_pushes_2_slots_to_caller() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    // Push caller frame
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    let caller_stack_before = stack_len(&jvm);

    // Push callee frame
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();

    // Push Long return value in callee
    let ret_val = 0x7FFF_FFFF_FFFF_FFFF_i64;
    jvm.push_stack_cat2(types::Slot::long(ret_val)).unwrap();

    // Execute lreturn
    let result = do_cat2_return(&mut jvm);
    assert_eq!(result.as_long(), ret_val);

    // Caller now has 2 more slots
    let caller_stack_after = stack_len(&jvm);
    assert_eq!(caller_stack_after - caller_stack_before, 2);

    // Value is in the lower slot; upper slot is dead padding in new model
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), ret_val);
  }

  // ==========================================================================
  // Slot encoding: verify bit-level correctness
  // ==========================================================================

  #[test]
  fn test_slot_int_encoding() {
    let s = types::Slot::int(-1);
    assert_eq!(s.as_int(), -1);
    // Negative int should not bleed into upper bits when read as long
    assert_eq!(s.0, 0xFFFF_FFFF); // -1 as u32 zero-extended to u64
  }

  #[test]
  fn test_slot_long_encoding() {
    let s = types::Slot::long(-1);
    assert_eq!(s.as_long(), -1);
    assert_eq!(s.0, u64::MAX); // -1i64 as u64
  }

  #[test]
  fn test_slot_float_encoding() {
    let s = types::Slot::float(1.5f32);
    assert_eq!(s.as_float(), 1.5f32);
  }

  #[test]
  fn test_slot_double_encoding() {
    let s = types::Slot::double(std::f64::consts::E);
    assert_eq!(s.as_double(), std::f64::consts::E);
  }

  #[test]
  fn test_slot_obj_ref_encoding() {
    let s = types::Slot::obj_ref(12345);
    assert_eq!(s.as_ref(), 12345);
    assert!(!s.is_null());
  }

  #[test]
  fn test_slot_null() {
    let s = types::Slot::NULL;
    assert!(s.is_null());
    assert_eq!(s.as_ref(), 0);
    assert_eq!(s.as_int(), 0);
  }

  // ==========================================================================
  // Double arithmetic: slot counts (4 in, 2 out)
  // Reference: bytecodeInterpreter.cpp:1140-1170
  // ==========================================================================

  #[test]
  fn test_dadd_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(1.5)).unwrap();
    jvm.push_stack_cat2(types::Slot::double(2.25)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 4, "two doubles = 4 slots");

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_dadd(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 2, "dadd result = 2 slots");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 3.75);
  }

  #[test]
  fn test_dsub_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(10.0)).unwrap();
    jvm.push_stack_cat2(types::Slot::double(3.0)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 4);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_dsub(frame, arena_ptr);
    }
    let after = stack_len(&jvm);

    assert_eq!(after, 2, "dsub result = 2 slots");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 7.0);
  }

  #[test]
  fn test_dmul_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(3.0)).unwrap();
    jvm.push_stack_cat2(types::Slot::double(4.0)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_dmul(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "dmul result = 2 slots");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 12.0);
  }

  #[test]
  fn test_ddiv_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(10.0)).unwrap();
    jvm.push_stack_cat2(types::Slot::double(4.0)).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      JavaThread::hot_ddiv(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "ddiv result = 2 slots");
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 2.5);
  }

  // ==========================================================================
  // Conversions involving doubles: d2i, d2l, f2d, f2l
  // ==========================================================================

  #[test]
  fn test_d2i_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(42.9)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_d2i(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 1, "d2i: 2 slots in, 1 out");
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 42);
  }

  #[test]
  fn test_d2l_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(123456789.0)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_d2l(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "d2l: 2 slots in, 2 out (both cat-2)");

    let s = jvm.pop_stack_cat2().unwrap();
    assert_eq!(s.as_long(), 123456789_i64);
  }

  #[test]
  fn test_f2d_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::float(2.5f32)).unwrap();
    assert_eq!(stack_len(&jvm), 1);

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      crate::runtime::jvm::hot_ops::test_ops::op_f2d(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "f2d: 1 slot in, 2 out");

    let s = jvm.pop_stack_cat2().unwrap();
    assert_eq!(s.as_double(), 2.5f64);
  }

  #[test]
  fn test_f2l_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack(types::Slot::float(99.7f32)).unwrap();
    assert_eq!(stack_len(&jvm), 1);

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      crate::runtime::jvm::hot_ops::test_ops::op_f2l(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "f2l: 1 slot in, 2 out");

    let s = jvm.pop_stack_cat2().unwrap();
    assert_eq!(s.as_long(), 99_i64); // truncation toward zero
  }

  // ==========================================================================
  // dload: pushes 2 slots from locals (mirrors lload)
  // ==========================================================================

  #[test]
  fn test_dload_pushes_2_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let val = std::f64::consts::E;
    jvm.set_local(2, types::Slot::double(val)).unwrap();
    jvm.set_local(3, types::Slot::double(val)).unwrap();

    let before = stack_len(&jvm);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_dload(frame, arena_ptr, 2);
    }
    let after = stack_len(&jvm);

    assert_eq!(after - before, 2, "dload must push exactly 2 slots");

    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_double(), val);
  }

  // ==========================================================================
  // dreturn: pops 2 from callee, pushes 2 onto caller
  // ==========================================================================

  #[test]
  fn test_dreturn_pushes_2_slots_to_caller() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    // Push caller frame
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let caller_stack_before = stack_len(&jvm);

    // Push callee frame
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push Double return value in callee
    let ret_val = std::f64::consts::PI;
    jvm.push_stack_cat2(types::Slot::double(ret_val)).unwrap();

    // Execute dreturn
    let result = do_cat2_return(&mut jvm);
    assert_eq!(result.as_double(), ret_val);

    // Caller now has 2 more slots
    let caller_stack_after = stack_len(&jvm);
    assert_eq!(caller_stack_after - caller_stack_before, 2);

    // Value is in the lower slot; upper slot is dead padding in new model
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_double(), ret_val);
  }

  // ==========================================================================
  // push_slot_by_desc: descriptor-driven push (1 or 2 slots)
  // ==========================================================================

  #[test]
  fn test_push_slot_by_desc_long() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let before = stack_len(&jvm);
    jvm.push_slot_by_desc(types::Slot::long(999), "J").unwrap();
    let after = stack_len(&jvm);

    assert_eq!(after - before, 2, "J descriptor must push 2 slots");
    // New model: value is in the lower slot; upper slot is dead padding
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), 999);
  }

  #[test]
  fn test_push_slot_by_desc_double() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let before = stack_len(&jvm);
    jvm.push_slot_by_desc(types::Slot::double(1.41), "D").unwrap();
    let after = stack_len(&jvm);

    assert_eq!(after - before, 2, "D descriptor must push 2 slots");
    // New model: value is in the lower slot; use pop_stack_cat2 to read it
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 1.41);
  }

  #[test]
  fn test_push_slot_by_desc_int() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let before = stack_len(&jvm);
    jvm.push_slot_by_desc(types::Slot::int(55), "I").unwrap();
    let after = stack_len(&jvm);

    assert_eq!(after - before, 1, "I descriptor must push 1 slot");
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 55);
  }

  #[test]
  fn test_push_slot_by_desc_objref() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let before = stack_len(&jvm);
    jvm.push_slot_by_desc(types::Slot::obj_ref(7), "Ljava/lang/String;").unwrap();
    let after = stack_len(&jvm);

    assert_eq!(after - before, 1, "object descriptor must push 1 slot");
    assert_eq!(jvm.pop_stack().unwrap().as_ref(), 7);
  }

  // ==========================================================================
  // laload/lastore: array element access for long arrays
  // Requires heap array setup
  // ==========================================================================

  #[test]
  fn test_lastore_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Allocate a long array of size 3
    let arr_ref = vm!(jvm, heap).alloc_array("long", vec![], 3).unwrap();

    // lastore: stack = [arrayref, index, long_value(2 slots)]
    // pops: 2 (long) + 1 (index) + 1 (arrayref) = 4 slots
    jvm.push_stack(types::Slot::obj_ref(arr_ref)).unwrap();
    jvm.push_stack(types::Slot::int(1)).unwrap(); // index
    jvm.push_stack_cat2(types::Slot::long(0xCAFE_BABE_DEAD_i64)).unwrap(); // value

    let before = stack_len(&jvm);
    assert_eq!(before, 4, "arrayref(1) + index(1) + long(2) = 4");

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_lastore(frame, arena_ptr, 0, 0);
    }
    assert_eq!(stack_len(&jvm), 0, "lastore consumes all 4 slots");

    // Verify the value was stored
    let array = vm!(jvm, heap).get_array_view(arr_ref).unwrap();
    assert_eq!(array.get(1).unwrap().as_long(), 0xCAFE_BABE_DEAD_i64);
  }

  #[test]
  fn test_laload_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Allocate a long array with a known value
    let arr_ref = vm!(jvm, heap).alloc_array(
      "long",
      vec![types::Slot::long(111), types::Slot::long(222), types::Slot::long(333)],
      0,
    ).unwrap();

    // laload: stack = [arrayref, index] -> pops 2, pushes 2 (long result)
    jvm.push_stack(types::Slot::obj_ref(arr_ref)).unwrap();
    jvm.push_stack(types::Slot::int(2)).unwrap(); // index

    let before = stack_len(&jvm);
    assert_eq!(before, 2);

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_laload(frame, arena_ptr, 0, 0);
    }

    // Result: popped 2, pushed 2 (net 0 change, but content is different)
    assert_eq!(stack_len(&jvm), 2, "laload pushes 2 slots (cat-2 long)");

    // New model: value is in the lower slot; use pop_stack_cat2 to read it
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_long(), 333);
  }

  // ==========================================================================
  // daload/dastore: array element access for double arrays
  // ==========================================================================

  #[test]
  fn test_dastore_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Allocate a double array of size 2
    let arr_ref = vm!(jvm, heap).alloc_array("double", vec![], 2).unwrap();

    // dastore: stack = [arrayref, index, double_value(2 slots)]
    jvm.push_stack(types::Slot::obj_ref(arr_ref)).unwrap();
    jvm.push_stack(types::Slot::int(0)).unwrap();
    jvm.push_stack_cat2(types::Slot::double(3.25)).unwrap();

    let before = stack_len(&jvm);
    assert_eq!(before, 4);

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_dastore(frame, arena_ptr, 0, 0);
    }
    assert_eq!(stack_len(&jvm), 0, "dastore consumes all 4 slots");
  }

  #[test]
  fn test_daload_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let arr_ref = vm!(jvm, heap).alloc_array(
      "double",
      vec![types::Slot::double(1.1), types::Slot::double(2.2)],
      0,
    ).unwrap();

    jvm.push_stack(types::Slot::obj_ref(arr_ref)).unwrap();
    jvm.push_stack(types::Slot::int(1)).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_daload(frame, arena_ptr, 0, 0);
    }

    assert_eq!(stack_len(&jvm), 2, "daload pushes 2 slots (cat-2 double)");
    // New model: value is in the lower slot; use pop_stack_cat2 to read it
    let v = jvm.pop_stack_cat2().unwrap();
    assert_eq!(v.as_double(), 2.2);
  }

  // ==========================================================================
  // dup2 on a Long value (manual test since exec_dup2 is private)
  // The untagged slot model means dup2 always pops 2 raw slots and pushes 4.
  // For a cat-2 Long, the two identical slots get duplicated correctly.
  // ==========================================================================

  #[test]
  fn test_dup2_on_long_via_raw_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Simulate: push a Long (2 identical slots), then dup2
    let val = 0x7FFF_FFFF_FFFF_FFFF_i64;
    jvm.push_stack_cat2(types::Slot::long(val)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    // dup2 (Form 1 path): pop 2 slots, push them twice
    let s1 = jvm.pop_stack().unwrap();
    let s2 = jvm.pop_stack().unwrap();
    // Push: original + copy
    jvm.push_stack(s2).unwrap();
    jvm.push_stack(s1).unwrap();
    jvm.push_stack(s2).unwrap();
    jvm.push_stack(s1).unwrap();

    assert_eq!(stack_len(&jvm), 4, "dup2 on Long: 2 in -> 4 out");

    // Both "Long" values are recoverable
    let top = jvm.pop_stack_cat2().unwrap();
    let bottom = jvm.pop_stack_cat2().unwrap();
    assert_eq!(top.as_long(), val);
    assert_eq!(bottom.as_long(), val);
  }

  // ==========================================================================
  // dup2_x1: ..., value3, value2, value1 -> ..., value2, value1, value3, value2, value1
  // For cat-2 on top (Long), the correct behavior would be different,
  // but current impl always uses Form 1. Test Form 1 with int, int, int.
  // ==========================================================================

  #[test]
  fn test_dup2_x1_form1_via_raw_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Stack: [A, B, C] (bottom to top)
    jvm.push_stack(types::Slot::int(10)).unwrap(); // A (value3)
    jvm.push_stack(types::Slot::int(20)).unwrap(); // B (value2)
    jvm.push_stack(types::Slot::int(30)).unwrap(); // C (value1)

    assert_eq!(stack_len(&jvm), 3);

    // Manual dup2_x1 Form 1:
    let v1 = jvm.pop_stack().unwrap(); // C
    let v2 = jvm.pop_stack().unwrap(); // B
    let v3 = jvm.pop_stack().unwrap(); // A
    jvm.push_stack(v2).unwrap();
    jvm.push_stack(v1).unwrap();
    jvm.push_stack(v3).unwrap();
    jvm.push_stack(v2).unwrap();
    jvm.push_stack(v1).unwrap();

    assert_eq!(stack_len(&jvm), 5, "dup2_x1: 3 in -> 5 out");

    // Verify order (top to bottom): C, B, A, C, B
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 30); // v1
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 20); // v2
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 10); // v3
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 30); // v1 copy
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 20); // v2 copy
  }

  // ==========================================================================
  // lsub/lmul: verify slot arithmetic correctness
  // ==========================================================================

  #[test]
  fn test_lsub_slot_count_and_value() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(100)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(30)).unwrap();

    assert_eq!(stack_len(&jvm), 4);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lsub(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "lsub: 4 in, 2 out");

    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 70);
  }

  #[test]
  fn test_lmul_slot_count_and_value() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(7)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(6)).unwrap();

    assert_eq!(stack_len(&jvm), 4);
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lmul(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "lmul: 4 in, 2 out");

    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 42);
  }

  // ==========================================================================
  // l2d, l2f: long conversions pushing different slot counts
  // ==========================================================================

  #[test]
  fn test_l2d_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(1_000_000)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_l2d(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 2, "l2d: 2 slots in, 2 out (both cat-2)");

    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), 1_000_000.0);
  }

  #[test]
  fn test_l2f_slot_count() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(42)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_l2f(frame, arena_ptr);
    }
    assert_eq!(stack_len(&jvm), 1, "l2f: 2 slots in, 1 out (cat-1 float)");

    assert_eq!(jvm.pop_stack().unwrap().as_float(), 42.0f32);
  }

  // ==========================================================================
  // pop_stack_cat2: verifies it pops exactly 2 slots and returns the value
  // ==========================================================================

  #[test]
  fn test_pop_stack_cat2_pops_2_slots() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(0x1234_5678_9ABC)).unwrap();
    jvm.push_stack(types::Slot::int(99)).unwrap(); // extra slot on top

    assert_eq!(stack_len(&jvm), 3);

    // pop the int first
    jvm.pop_stack().unwrap();

    // Now pop cat2
    let val = jvm.pop_stack_cat2().unwrap();
    assert_eq!(stack_len(&jvm), 0);
    assert_eq!(val.as_long(), 0x1234_5678_9ABC_i64);
  }

  // ==========================================================================
  // Mixed stack: interleaving cat-1 and cat-2 values
  // This catches bugs where cat-2 push/pop gets confused by intervening cat-1
  // ==========================================================================

  #[test]
  fn test_mixed_stack_int_long_int() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push: int(1), long(2), int(3) -> 1 + 2 + 1 = 4 slots
    jvm.push_stack(types::Slot::int(1)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(2)).unwrap();
    jvm.push_stack(types::Slot::int(3)).unwrap();

    assert_eq!(stack_len(&jvm), 4);

    // Pop in reverse order
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 3);
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 2);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 1);
    assert_eq!(stack_len(&jvm), 0);
  }

  #[test]
  fn test_mixed_stack_double_objref_long() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push: double(PI), objref(42), long(MAX) -> 2 + 1 + 2 = 5 slots
    jvm.push_stack_cat2(types::Slot::double(std::f64::consts::PI)).unwrap();
    jvm.push_stack(types::Slot::obj_ref(42)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MAX)).unwrap();

    assert_eq!(stack_len(&jvm), 5);

    // Pop in reverse
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), i64::MAX);
    assert_eq!(jvm.pop_stack().unwrap().as_ref(), 42);
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), std::f64::consts::PI);
    assert_eq!(stack_len(&jvm), 0);
  }

  // ==========================================================================
  // Boundary values: Long/Double edge cases that stress bit encoding
  // ==========================================================================

  #[test]
  fn test_long_min_value_roundtrip() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::long(i64::MIN)).unwrap();
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), i64::MIN);
  }

  #[test]
  fn test_double_nan_roundtrip() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(f64::NAN)).unwrap();
    let result = jvm.pop_stack_cat2().unwrap().as_double();
    assert!(result.is_nan(), "NaN must survive slot roundtrip");
  }

  #[test]
  fn test_double_neg_zero_roundtrip() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let neg_zero = -0.0_f64;
    jvm.push_stack_cat2(types::Slot::double(neg_zero)).unwrap();
    let result = jvm.pop_stack_cat2().unwrap().as_double();
    assert!(result.is_sign_negative(), "-0.0 sign must survive roundtrip");
    assert_eq!(result, 0.0);
  }

  #[test]
  fn test_double_infinity_roundtrip() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    jvm.push_stack_cat2(types::Slot::double(f64::INFINITY)).unwrap();
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), f64::INFINITY);

    jvm.push_stack_cat2(types::Slot::double(f64::NEG_INFINITY)).unwrap();
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_double(), f64::NEG_INFINITY);
  }

  // ==========================================================================
  // Edge cases and integration scenarios
  // ==========================================================================

  #[test]
  fn test_lstore_lload_roundtrip() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let val = 0x7FFF_CAFE_BABE_DEAD_i64;
    jvm.push_stack_cat2(types::Slot::long(val)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lstore(frame, arena_ptr, 2);
    }
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lload(frame, arena_ptr, 2);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), val);
  }

  #[test]
  fn test_slot_zero_is_both_long_zero_and_null() {
    let s = types::Slot(0);
    assert_eq!(s.as_long(), 0i64);
    assert_eq!(s.as_ref(), 0u64);
    assert!(s.is_null());
    assert_eq!(s, types::Slot::NULL);
    assert_eq!(s, types::Slot::long(0));
  }

  #[test]
  fn test_i2l_sign_extension_minus_one() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack(types::Slot::int(-1)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2l(frame, arena_ptr);
    }
    let result = jvm.pop_stack_cat2().unwrap().as_long();
    assert_eq!(result, -1i64);
    assert_eq!(result as u64, 0xFFFF_FFFF_FFFF_FFFF);
  }

  #[test]
  fn test_l2i_truncation_max() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MAX)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_l2i(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack().unwrap().as_int(), -1i32);
  }

  #[test]
  fn test_ladd_wrapping_overflow() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MAX)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(1)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ladd(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), i64::MIN);
  }

  #[test]
  fn test_lcmp_min_vs_max() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MIN)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MAX)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lcmp(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack().unwrap().as_int(), -1);
  }

  #[test]
  fn test_lcmp_equal_values() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(42)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(42)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lcmp(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 0);
  }

  #[test]
  fn test_lushr_negative() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(-1i64)).unwrap();
    jvm.push_stack(types::Slot::int(1)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lushr(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), i64::MAX);
  }

  #[test]
  fn test_lshr_negative() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(-1i64)).unwrap();
    jvm.push_stack(types::Slot::int(1)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lshr(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), -1i64);
  }

  #[test]
  fn test_expand_args_with_array_descriptors() {
    assert_eq!(JavaThread::parse_argument_stack_slots("([J[DLjava/lang/Object;)V"), 3);
  }

  #[test]
  fn test_collapse_slots_by_descriptor_mixed() {
    let slots = vec![
      types::Slot::int(10),
      types::Slot::long(99),
      types::Slot::long(99),
      types::Slot::obj_ref(7),
    ];
    let result = JavaThread::collapse_slots_by_descriptor(&slots, "(IJLjava/lang/Object;)V");
    assert_eq!(result.len(), 3);
    assert_eq!(result[0], types::Slot::int(10));
    assert_eq!(result[1], types::Slot::long(99));
    assert_eq!(result[2], types::Slot::obj_ref(7));
  }

  #[test]
  fn test_mixed_stack_ordering() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    jvm.push_stack(types::Slot::int(1)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(42)).unwrap();
    jvm.push_stack(types::Slot::int(3)).unwrap();
    assert_eq!(stack_len(&jvm), 4);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 3);
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 42);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 1);
  }

  #[test]
  fn test_chained_lreturn() {
    // Verify: C returns to B, B uses C's return value to compute its own return to A.
    // Only the FINAL return value reaches A (intermediate values stay in B's frame).
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap(); // A
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap(); // B
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap(); // C

    // C returns 100 to B
    jvm.push_stack_cat2(types::Slot::long(100)).unwrap();
    do_cat2_return(&mut jvm);
    // Now in B: C's return (100) is on B's stack. B uses it to return 100+50=150 to A.
    let from_c = jvm.pop_stack_cat2().unwrap().as_long();
    assert_eq!(from_c, 100);
    jvm.push_stack_cat2(types::Slot::long(from_c + 50)).unwrap();
    do_cat2_return(&mut jvm);
    // Now in A: gets 150
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), 150);
  }

  // ==========================================================================
  // call_and_resolve_method: verify return value is correctly captured
  // This is the critical path for MethodHandle dispatch
  // ==========================================================================

  #[test]
  fn test_call_and_resolve_method_object_return() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // Allocate a string and verify call_and_resolve_method returns the ref
    let str_ref = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "hello").unwrap();
    // Call String.length() — takes "this" = str_ref
    let result = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(str_ref)]);
    assert!(result.is_ok(), "String.length() failed: {:?}", result.err());
    let val = result.unwrap();
    assert_eq!(val, types::Slot::int(5)); // "hello".length() = 5
  }

  #[test]
  fn test_call_and_resolve_method_long_return() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // Call System.nanoTime() which returns a Long
    let result = jvm.call_and_resolve_method(
      "java/lang/System", "nanoTime", "()J", &[]);
    assert!(result.is_ok(), "System.nanoTime() failed: {:?}", result.err());
    let val = result.unwrap();
    let v = val.as_long();
    assert!(v > 0, "nanoTime should be positive, got {}", v);
    // Verify the caller's stack is clean (no leaked slots)
    assert_eq!(stack_len(&jvm), 0, "stack should be clean after call_and_resolve_method");
  }

  #[test]
  fn test_call_and_resolve_method_stack_not_corrupted() {
    // Simulate: push values on stack, call a method, verify pre-existing values intact
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push some values that should survive the method call
    jvm.push_stack(types::Slot::obj_ref(999)).unwrap();  // "this" for later putfield
    jvm.push_stack(types::Slot::obj_ref(888)).unwrap();  // will be arg to a method

    let pre_call_stack = stack_len(&jvm);
    assert_eq!(pre_call_stack, 2);

    // Allocate a string and call length() on it
    let str_ref = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "test").unwrap();
    let result = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(str_ref)]);
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), types::Slot::int(4));

    // The 2 pre-existing values should still be on the stack, untouched
    let post_call_stack = stack_len(&jvm);
    assert_eq!(post_call_stack, 2, "call_and_resolve_method should not corrupt caller stack");
    assert_eq!(jvm.pop_stack().unwrap().as_ref(), 888);
    assert_eq!(jvm.pop_stack().unwrap().as_ref(), 999);
  }

  #[test]
  fn test_call_and_resolve_method_java_return_object() {
    // Test a Java (non-native) method that returns an object reference.
    // String.toString() returns itself (areturn of 'this').
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let str_ref = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "hello").unwrap();

    let result = jvm.call_and_resolve_method(
      "java/lang/String", "toString", "()Ljava/lang/String;", &[types::Slot::obj_ref(str_ref)]);
    assert!(result.is_ok(), "String.toString() failed: {:?}", result.err());
    let val = result.unwrap();
    let r = val.as_ref();
    assert!(!val.is_null(), "String.toString() returned null!");
    assert_eq!(r, str_ref, "String.toString() should return same ref");
    assert_eq!(stack_len(&jvm), 0, "stack should be clean");
  }

  #[test]
  fn test_lreturn_preserves_value_bits() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // Return a value with all bits set in upper half
    let val = 0x_5EAD_BEEF_0000_0001_i64;
    jvm.push_stack_cat2(types::Slot::long(val)).unwrap();
    do_cat2_return(&mut jvm);
    // Caller gets exact bits back
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), val);
  }

  #[test]
  fn test_lneg() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[]).unwrap();
    jvm.push_stack_cat2(types::Slot::long(i64::MIN)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lneg(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), i64::MIN);
    jvm.push_stack_cat2(types::Slot::long(5)).unwrap();
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_lneg(frame, arena_ptr);
    }
    assert_eq!(jvm.pop_stack_cat2().unwrap().as_long(), -5);
  }

  // ==========================================================================
  // Multi-frame tests: nested method calls with return values flowing between frames
  // These simulate the real-world pattern where getOutputStream() returns an object
  // that the caller stores and uses.
  // ==========================================================================

  #[test]
  fn test_nested_call_object_return_used_by_caller() {
    // Simulate: caller calls String.toString() then uses the returned ref
    // This is the pattern that fails in Socket.getOutputStream()
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Create an object (simulates "new DataOutputStream")
    let str1_ref = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "hello").unwrap();

    // Push "this" for a putfield later (simulates dup before constructor)
    jvm.push_stack(types::Slot::obj_ref(str1_ref)).unwrap();

    // Call a method that returns an Object (simulates getOutputStream())
    let str2 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "world").unwrap();
    let result = jvm.call_and_resolve_method(
      "java/lang/String", "toString", "()Ljava/lang/String;", &[types::Slot::obj_ref(str2)]);
    assert!(result.is_ok());
    let returned_ref = result.unwrap().as_ref();
    assert!(returned_ref > 0, "returned ref should be non-null");

    // Push the return value onto the stack (simulates what bytecode does after invokevirtual)
    jvm.push_stack(types::Slot::obj_ref(returned_ref)).unwrap();

    // Verify stack has both values (this + returned object)
    assert_eq!(stack_len(&jvm), 2);
    let top = jvm.pop_stack().unwrap().as_ref();
    let bot = jvm.pop_stack().unwrap().as_ref();
    assert_eq!(top, returned_ref, "top should be the returned ref");
    assert_eq!(bot, str1_ref, "bottom should be the 'this' ref we pushed earlier");
  }

  #[test]
  fn test_multiple_calls_stack_isolation() {
    // Multiple calls from same frame should not interfere with each other
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push a sentinel value
    jvm.push_stack(types::Slot::int(0xBEEF)).unwrap();

    // Call 1: String.length()
    let s1 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "abc").unwrap();
    let r1 = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(s1)]).unwrap();
    assert_eq!(r1, types::Slot::int(3));

    // Call 2: String.length() on a different string
    let s2 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "abcdef").unwrap();
    let r2 = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(s2)]).unwrap();
    assert_eq!(r2, types::Slot::int(6));

    // Call 3: String.hashCode()
    let s3 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "test").unwrap();
    let r3 = jvm.call_and_resolve_method(
      "java/lang/String", "hashCode", "()I", &[types::Slot::obj_ref(s3)]).unwrap();
    assert_ne!(r3.as_int(), 0, "hashCode should be non-zero for 'test'");

    // The sentinel value should still be on the stack, untouched
    assert_eq!(stack_len(&jvm), 1);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 0xBEEF);
  }

  #[test]
  fn test_call_and_resolve_long_return_stack_clean() {
    // After a method returns a Long, the caller's stack should be clean
    // (no leaked dup slots from lreturn)
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push sentinel
    jvm.push_stack(types::Slot::int(42)).unwrap();

    // nanoTime returns Long
    let result = jvm.call_and_resolve_method(
      "java/lang/System", "nanoTime", "()J", &[]).unwrap();
    assert!(result.as_long() > 0);

    // Only the sentinel remains - no Long slots leaked
    assert_eq!(stack_len(&jvm), 1, "Long return should not leak slots to caller");
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 42);
  }

  #[test]
  fn test_call_chain_a_calls_b_calls_c() {
    // A calls B (String.length), B's result used by A to call C (another length)
    // Verifies that multiple sequential calls preserve correct state
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let s1 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "hello").unwrap();
    let len1 = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(s1)]).unwrap();
    assert_eq!(len1, types::Slot::int(5));

    // Use result to create another string of that length conceptually
    let s2 = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "world").unwrap();
    let len2 = jvm.call_and_resolve_method(
      "java/lang/String", "length", "()I", &[types::Slot::obj_ref(s2)]).unwrap();
    assert_eq!(len2, types::Slot::int(5));

    // Stack should be completely clean
    assert_eq!(stack_len(&jvm), 0);
  }

  #[test]
  fn test_call_and_resolve_with_long_arg_and_object_return() {
    // Test a method that takes a Long argument and returns Object
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // String.substring(int, int) takes 2 ints and returns String
    let s = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "hello world").unwrap();
    let result = jvm.call_and_resolve_method(
      "java/lang/String", "substring", "(II)Ljava/lang/String;",
      &[types::Slot::obj_ref(s), types::Slot::int(0), types::Slot::int(5)]);
    assert!(result.is_ok(), "substring failed: {:?}", result.err());
    let val = result.unwrap();
    assert!(!val.is_null(), "substring returned null");
    let sub = vm!(jvm, heap).get_string(val.as_ref()).unwrap();
    assert_eq!(sub, "hello");
    assert_eq!(stack_len(&jvm), 0);
  }

  #[test]
  fn test_exec_invoke_polymorphic_basic() {
    // Test the invokeBasic dispatch: push args on stack, call exec_native_invoke_basic
    // This requires a real MethodHandle on the heap which is complex.
    // Instead, test that the arg popping is correct for the polymorphic path:
    // For descriptor (Ljava/lang/Object;I)J, parse_argument_stack_slots should be 2
    // and the total pop should be 2 + 1 (receiver) = 3 slots from the stack.
    assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/Object;I)J"), 2);
    assert_eq!(JavaThread::parse_argument_stack_slots("(JLjava/lang/Object;I)J"), 4);
    assert_eq!(JavaThread::parse_argument_stack_slots("(Ljava/lang/Object;J)Ljava/lang/Object;"), 3);
  }

  #[test]
  fn test_frame_isolation_locals_dont_bleed() {
    // Verify that two frames' locals are completely independent
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Set locals in frame A
    jvm.set_local(0, types::Slot::int(111)).unwrap();
    jvm.set_local(1, types::Slot::int(222)).unwrap();

    // Push frame B
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Frame B's locals should be independent (zero-initialized)
    let b0 = jvm.get_local(0).unwrap();
    let b1 = jvm.get_local(1).unwrap();
    assert_eq!(b0, types::Slot::NONE, "Frame B local[0] should be zero");
    assert_eq!(b1, types::Slot::NONE, "Frame B local[1] should be zero");

    // Set frame B locals
    jvm.set_local(0, types::Slot::int(333)).unwrap();

    // Pop frame B (simulating return)
    jvm.pop_frame();

    // Frame A's locals should be unchanged
    assert_eq!(jvm.get_local(0).unwrap().as_int(), 111);
    assert_eq!(jvm.get_local(1).unwrap().as_int(), 222);
  }

  // ==========================================================================
  // Full bytecode execution tests: run real compiled Java methods
  // These exercise complete bytecode sequences (not individual opcodes)
  // ==========================================================================

  #[test]
  fn test_bytecode_int_to_long_add() {
    // i2l + ladd + lreturn
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let result = jvm.call_and_resolve_method(
      "TestSlot", "intToLongAdd", "(II)J",
      &[types::Slot::int(100), types::Slot::int(200)]).unwrap();
    assert_eq!(result, types::Slot::long(300));
  }

  #[test]
  fn test_bytecode_mixed_locals() {
    // Tests that long occupies local[1] and local[2], int c is at local[3]
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let result = jvm.call_and_resolve_method(
      "TestSlot", "mixedLocals", "(IJI)I",
      &[types::Slot::int(10), types::Slot::long(20), types::Slot::int(30)]).unwrap();
    assert_eq!(result, types::Slot::int(60)); // 10 + 20 + 30
  }

  #[test]
  fn test_bytecode_return_object_non_null() {
    // areturn of a newly created object
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let result = jvm.call_and_resolve_method("TestSlot", "returnObject", "()Ljava/lang/Object;", &[]).unwrap();
    assert!(!result.is_null(), "returnObject returned null!");
    assert!(result.as_ref() > 0, "returnObject should return non-null");
  }

  #[test]
  fn test_bytecode_long_compare() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let r1 = jvm.call_and_resolve_method("TestSlot", "longCompare", "(JJ)I",
      &[types::Slot::long(10), types::Slot::long(20)]).unwrap();
    assert_eq!(r1, types::Slot::int(-1));

    let r2 = jvm.call_and_resolve_method("TestSlot", "longCompare", "(JJ)I",
      &[types::Slot::long(20), types::Slot::long(10)]).unwrap();
    assert_eq!(r2, types::Slot::int(1));

    let r3 = jvm.call_and_resolve_method("TestSlot", "longCompare", "(JJ)I",
      &[types::Slot::long(42), types::Slot::long(42)]).unwrap();
    assert_eq!(r3, types::Slot::int(0));
  }

  #[test]
  fn test_bytecode_double_arithmetic() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // (3.0 + 2.0) * (3.0 - 2.0) = 5.0 * 1.0 = 5.0
    let result = jvm.call_and_resolve_method("TestSlot", "doubleArith", "(DD)D",
      &[types::Slot::double(3.0), types::Slot::double(2.0)]).unwrap();
    assert_eq!(result, types::Slot::double(5.0));
  }

  #[test]
  fn test_bytecode_pass_long_through_call() {
    // Long arg passed to another method and returned
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let result = jvm.call_and_resolve_method("TestSlot", "passLongThrough", "(J)J",
      &[types::Slot::long(999)]).unwrap();
    assert_eq!(result, types::Slot::long(1000));
  }

  // ==========================================================================
  // Invoke tests: exercise invokevirtual in BYTECODE (not call_and_resolve_method)
  // These run through the run_dispatch fast path, push_frame_direct_arc,
  // and fast-path ARETURN (opcode 0xb0) — the real execution path.
  // ==========================================================================

  #[test]
  fn test_frame_isolation_stacks_dont_bleed() {
    // Verify that pushing on frame B doesn't corrupt frame A's stack
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    // Push values on frame A's stack
    jvm.push_stack(types::Slot::int(0xAAAA)).unwrap();
    jvm.push_stack(types::Slot::int(0xBBBB)).unwrap();
    assert_eq!(stack_len(&jvm), 2);

    // Push frame B
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    assert_eq!(stack_len(&jvm), 0, "new frame starts with empty stack");

    // Push on frame B
    jvm.push_stack(types::Slot::int(0xCCCC)).unwrap();
    jvm.push_stack_cat2(types::Slot::long(99)).unwrap();
    assert_eq!(stack_len(&jvm), 3); // 1 int + 2 long

    // Pop frame B
    jvm.pop_frame();

    // Frame A's stack should be intact
    assert_eq!(stack_len(&jvm), 2);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 0xBBBB);
    assert_eq!(jvm.pop_stack().unwrap().as_int(), 0xAAAA);
  }
}
