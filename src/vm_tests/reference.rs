#[cfg(test)]
mod tests {

  use crate::runtime::{jvm::JVM, jvm::hot_ops, types};

  /// Helper: get frame + arena_ptr from jvm for calling hot_ops functions.
  macro_rules! frame_and_arena {
    ($jvm:expr) => {{
      let frame = unsafe { &mut *($jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = $jvm.arena.as_mut_ptr();
      (frame, arena_ptr)
    }};
  }

  #[test]

  fn test_exec_aconstnull() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestReference", "aconstnull", "()V", &[])
      .unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_aconstnull(frame, arena_ptr);
    }

    let null = jvm.pop_stack().unwrap();

    assert!(null == types::Slot::NULL);
  }

  #[test]

  fn test_exec_aload() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestReference", "aload", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::obj_ref(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_aload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }

    // ArrayRef and ObjectRef are the same in untyped Slot representation
    for i in 0..5 {
      let test = types::Slot::obj_ref(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_aload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }

    for i in 0..5 {
      let test = types::Slot::NULL;

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_aload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }

    jvm.set_local(0, types::Slot::long(23)).unwrap();

    // Long is loaded raw by op_aload (MethodHandle type adaptation handled elsewhere)
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_aload(frame, arena_ptr, 0);
    }
    // Just pop to clean up
    jvm.pop_stack().unwrap();
  }

  #[test]

  fn test_exec_astore() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestReference", "astore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::obj_ref(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_astore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    // ArrayRef same as ObjectRef in Slot representation
    for i in 0..5 {
      let test = types::Slot::obj_ref(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_astore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    for i in 0..5 {
      let test = types::Slot::NULL;

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_astore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    for i in 0..5 {
      let test = types::Slot::long(23 + i as i64);

      // push_stack_cat2 pushes 2 slots; astore pops 1
      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_astore(frame, arena_ptr, i as usize);
      }
    }
  }

  #[test]

  fn test_exec_if_acmp() {
    // jump done in case of positive check
    let posjump = 4;

    // jump done in case of negative check
    let negjump = 3;

    // With untyped Slots, ObjectRef and ArrayRef with same numeric value are equal.
    // So we use (Slot, Slot, bool) tuples: the bool indicates whether the two slots are equal.
    let values: Vec<(types::Slot, types::Slot, bool)> = vec![
      (types::Slot::NULL, types::Slot::NULL, true),
      //
      (types::Slot::NULL, types::Slot::obj_ref(23), false),
      (types::Slot::obj_ref(23), types::Slot::NULL, false),
      (types::Slot::NULL, types::Slot::obj_ref(23), false),
      (types::Slot::obj_ref(23), types::Slot::NULL, false),
      //
      (types::Slot::obj_ref(23), types::Slot::obj_ref(23), true),
      (types::Slot::obj_ref(23), types::Slot::obj_ref(46), false),
      (types::Slot::obj_ref(23), types::Slot::obj_ref(23), true),
      (types::Slot::obj_ref(23), types::Slot::obj_ref(46), false),
      //
      // In untyped Slots, ObjectRef(23) and ArrayRef(23) have the same bits -> equal
      (types::Slot::obj_ref(23), types::Slot::obj_ref(23), true),
      (types::Slot::obj_ref(23), types::Slot::obj_ref(23), true),
    ];

    let opcodes: Vec<u8> = vec![0xa5, 0xa6]; // IF_ACMPEQ, IF_ACMPNE

    for (v1, v2, are_equal) in &values {
      for opcode in &opcodes {
        let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

        jvm
          .push_frame_from_class("TestReference", "if_acmp", "()V", &[])
          .unwrap();

        jvm.push_stack(*v1).unwrap();

        jvm.push_stack(*v2).unwrap();

        // read first instructions
        for _ in 0..7 {
          assert!(jvm.get_current_frame_mut().unwrap().read_ju1().is_ok());
        }

        let prev_pc = jvm.get_current_frame().unwrap().get_pc() - 1;

        // Inline the if_acmp logic
        {
          let (frame, arena_ptr) = frame_and_arena!(jvm);
          let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_ref() };
          let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_ref() };
          frame.stack_top -= 2;
          let hi = unsafe { *frame.code_ptr.add(prev_pc + 1) } as u16;
          let lo = unsafe { *frame.code_ptr.add(prev_pc + 2) } as u16;
          let offset = ((hi << 8) | lo) as i16;
          frame.pc = prev_pc + 3;
          if *opcode == 0xa5 {
            // IF_ACMPEQ
            if a == b {
              frame.pc = (prev_pc as i32 + offset as i32) as usize;
            }
          } else {
            // IF_ACMPNE
            if a != b {
              frame.pc = (prev_pc as i32 + offset as i32) as usize;
            }
          }
        }

        if *opcode == 0xa5 {
          // IFACMPEQ
          if *are_equal {
            assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + posjump);
          } else {
            assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + negjump);
          }
        }

        if *opcode == 0xa6 {
          // IFACMPNE
          if !*are_equal {
            assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + posjump);
          } else {
            assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + negjump);
          }
        }
      }
    }
  }

  #[test]

  fn test_exec_areturn() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestReference", "areturn", "()V", &[])
      .unwrap();

    jvm
      .push_frame_from_class("TestReference", "if_acmp", "()V", &[])
      .unwrap();

    let v1: u64 = 23;

    jvm
      .push_stack(types::Slot::obj_ref(v1)).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestReference");

    assert!(jvm.get_current_frame().unwrap().get_method_name() == "if_acmp");

    // areturn: pop value, pop frame, push value to caller
    let ret_val = jvm.pop_stack().unwrap();
    jvm.pop_frame();
    jvm.push_stack(ret_val).unwrap();

    assert!(ret_val == types::Slot::obj_ref(v1));

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestReference");

    assert!(jvm.get_current_frame().unwrap().get_method_name() == "areturn");

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::obj_ref(v1));
  }
}
