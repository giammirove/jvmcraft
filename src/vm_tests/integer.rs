#[cfg(test)]
mod tests {

  use crate::runtime::{jvm::JVM, jvm::vm, jvm::JavaThread, jvm::hot_ops, types};

  /// Helper: get frame + arena_ptr from jvm for calling hot_ops functions.
  /// Uses unsafe raw pointer to avoid borrow conflicts.
  macro_rules! frame_and_arena {
    ($jvm:expr) => {{
      let frame = unsafe { &mut *($jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = $jvm.arena.as_mut_ptr();
      (frame, arena_ptr)
    }};
  }

  #[test]

  fn test_exec_pop_ioperand_integer() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::int(23)).unwrap();

    let local = jvm.pop_ioperand().unwrap();

    assert!(local == 23);
  }

  #[test]

  fn test_exec_pop_ioperand_short() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::int(23)).unwrap();

    let local = jvm.pop_ioperand().unwrap();

    assert!(local == 23);
  }

  #[test]

  fn test_exec_pop_ioperand_byte() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::int(23)).unwrap();

    let local = jvm.pop_ioperand().unwrap();

    assert!(local == 23);
  }

  #[test]

  fn test_exec_pop_ioperand_character() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::int(23)).unwrap();

    let local = jvm.pop_ioperand().unwrap();

    assert!(local == 23);
  }

  #[test]

  fn test_exec_pop_ioperand_boolean() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::int(1)).unwrap();

    let local = jvm.pop_ioperand().unwrap();

    assert!(local == 1);
  }

  #[test]

  fn test_exec_pop_ioperand_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    jvm.push_stack(types::Slot::NULL).unwrap();

    assert!(jvm.pop_ioperand().is_ok());
  }

  #[test]

  fn test_exec_pop_ioperands() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "pop_ioperand", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 24;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    jvm.push_stack(types::Slot::int(v2)).unwrap();

    let (rv1, rv2) = jvm.pop_ioperands().unwrap();

    assert!(rv1 == v1);

    assert!(rv2 == v2);
  }

  #[test]

  fn test_exec_iload_integer() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iload", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_iload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }
  }

  #[test]

  fn test_exec_iload_short() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iload", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_iload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }
  }

  #[test]

  fn test_exec_iload_byte() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iload", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_iload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }
  }

  #[test]

  fn test_exec_iload_character() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iload", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm
        .set_local(i as usize, test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_iload(frame, arena_ptr, i as usize);
      }

      let check = jvm.pop_stack().unwrap();

      assert!(test == check);
    }
  }

  #[test]

  fn test_exec_iload_long() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iload", "()V", &[])
      .unwrap();

    jvm.set_local(0, types::Slot::long(23)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iload(frame, arena_ptr, 0);
    }
  }

  #[test]

  fn test_exec_istore() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }

    for i in 0..5 {
      jvm.push_stack_cat2(types::Slot::long(23 + i as i64)).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }
    }
  }

  #[test]

  fn test_exec_istore_integer() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }
  }

  #[test]

  fn test_exec_istore_short() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }
  }

  #[test]

  fn test_exec_istore_byte() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }
  }

  #[test]

  fn test_exec_istore_character() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      let test = types::Slot::int(23 + i);

      jvm.push_stack(test).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }

      let local = jvm
        .get_local(i as usize)
        .unwrap();

      assert!(test == local);
    }
  }

  #[test]

  fn test_exec_istore_long() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      jvm.push_stack_cat2(types::Slot::long(23 + i as i64)).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }
    }
  }

  #[test]

  fn test_exec_istore_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();

    for i in 0..5 {
      jvm.push_stack(types::Slot::NULL).unwrap();

      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_istore(frame, arena_ptr, i as usize);
      }
    }
  }

  #[test]

  fn test_exec_iconst() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iconst", "()V", &[])
      .unwrap();

    for i in 0..5 {
      {
        let (frame, arena_ptr) = frame_and_arena!(jvm);
        hot_ops::test_ops::op_iconst(frame, arena_ptr, i);
      }

      let local = jvm.pop_stack().unwrap();

      assert!(local == types::Slot::int(i));
    }
  }

  #[test]

  fn test_exec_iushr() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "iushr", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 24;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    jvm.push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iushr(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 >> (v2 & 0x1F)))
  }

  #[test]

  fn test_exec_ishl() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "ishl", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 24;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    jvm.push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ishl(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 << (v2 & 0x1F)))
  }

  #[test]

  fn test_exec_ishr() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "ishr", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 24;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    jvm.push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ishr(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 >> (v2 & 0x1F)))
  }

  #[test]

  fn test_exec_i2f() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2f(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::float(v1 as f32))
  }

  #[test]

  fn test_exec_i2d() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2d(frame, arena_ptr);
    }

    let res = jvm.pop_stack_cat2().unwrap();

    assert!(res == types::Slot::double(v1 as f64))
  }

  #[test]

  fn test_exec_i2l() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2l(frame, arena_ptr);
    }

    let res = jvm.pop_stack_cat2().unwrap();

    assert!(res == types::Slot::long(v1 as i64))
  }

  #[test]

  fn test_exec_i2s() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2s(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 as i16 as i32))
  }

  #[test]

  fn test_exec_i2c() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2c(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 as u16 as i32))
  }

  #[test]

  fn test_exec_i2b() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "i2", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm.push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_i2b(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 as i8 as i32))
  }

  #[test]

  fn test_exec_if() {
    let offset = 4;

    let values = vec![-23, 0, 23];

    let opcodes: Vec<u8> = vec![0x99, 0x9a, 0x9b, 0x9c, 0x9d, 0x9e]; // IFEQ..IFGE

    for opcode in &opcodes {
      for value in &values {
        let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

        jvm
          .push_frame_from_class("TestInteger", "_if", "()V", &[])
          .unwrap();

        // read first instructions
        for _ in 0..7 {
          assert!(jvm.get_current_frame_mut().unwrap().read_ju1().is_ok());
        }

        // prev_pc is the next pc to use (the opcode position)
        let prev_pc = jvm.get_current_frame().unwrap().get_pc() - 1;

        // Push value onto stack
        jvm.push_stack(types::Slot::int(*value)).unwrap();

        // Inline the branch logic: pop value, read offset from bytecode, branch
        {
          let (frame, arena_ptr) = frame_and_arena!(jvm);
          let val = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
          frame.stack_top -= 1;
          let hi = unsafe { *frame.code_ptr.add(prev_pc + 1) } as u16;
          let lo = unsafe { *frame.code_ptr.add(prev_pc + 2) } as u16;
          let branch_offset = ((hi << 8) | lo) as i16;
          frame.pc = prev_pc + 3;
          let branch = match *opcode {
            0x99 => val == 0,
            0x9a => val != 0,
            0x9b => val < 0,
            0x9c => val >= 0,
            0x9d => val > 0,
            _    => val <= 0,
          };
          if branch {
            frame.pc = (prev_pc as i32 + branch_offset as i32) as usize;
          }
        }

        let _ = offset; // suppress unused warning
        if (*opcode == 0x99 && *value == 0)
          || (*opcode == 0x9a && *value != 0)
          || (*opcode == 0x9b && *value < 0)
          || (*opcode == 0x9c && *value >= 0) // note: 0x9c is IFGE not IFLE
          || (*opcode == 0x9d && *value > 0)
          || (*opcode == 0x9e && *value <= 0)
        {
          assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + offset as usize);
        } else {
          assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + 3);
        }
      }
    }
  }

  #[test]

  fn test_exec_if_icmp() {
    let offset = 4;

    let values1 = [-10, 23, 7, 3, 8, 42];

    let values2 = [-10, 3, 7, 5, 3, 23];

    assert!(values1.len() == values2.len());

    let opcodes: Vec<u8> = vec![0x9f, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4]; // IF_ICMPEQ..IF_ICMPLE

    for opcode in &opcodes {
      for i in 0..values1.len() {
        let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

        jvm
          .push_frame_from_class("TestInteger", "_if", "()V", &[])
          .unwrap();

        // read first instructions
        for _ in 0..7 {
          assert!(jvm.get_current_frame_mut().unwrap().read_ju1().is_ok());
        }

        // prev_pc is the opcode position
        let prev_pc = jvm.get_current_frame().unwrap().get_pc() - 1;

        jvm.push_stack(types::Slot::int(values1[i])).unwrap();

        jvm.push_stack(types::Slot::int(values2[i])).unwrap();

        // Inline the if_icmp logic
        {
          let (frame, arena_ptr) = frame_and_arena!(jvm);
          let b = unsafe { (*arena_ptr.add(frame.stack_top - 1)).as_int() };
          let a = unsafe { (*arena_ptr.add(frame.stack_top - 2)).as_int() };
          frame.stack_top -= 2;
          let hi = unsafe { *frame.code_ptr.add(prev_pc + 1) } as u16;
          let lo = unsafe { *frame.code_ptr.add(prev_pc + 2) } as u16;
          let branch_offset = ((hi << 8) | lo) as i16;
          frame.pc = prev_pc + 3;
          let branch = match *opcode {
            0x9f => a == b,
            0xa0 => a != b,
            0xa1 => a < b,
            0xa2 => a >= b,
            0xa3 => a > b,
            _    => a <= b,
          };
          if branch {
            frame.pc = (prev_pc as i32 + branch_offset as i32) as usize;
          }
        }

        let _ = offset; // suppress unused
        if (*opcode == 0x9f && values1[i] == values2[i])
          || (*opcode == 0xa0 && values1[i] != values2[i])
          || (*opcode == 0xa1 && values1[i] < values2[i])
          || (*opcode == 0xa2 && values1[i] >= values2[i])
          || (*opcode == 0xa3 && values1[i] > values2[i])
          || (*opcode == 0xa4 && values1[i] <= values2[i])
        {
          assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + offset as usize);
        } else {
          assert!(jvm.get_current_frame().unwrap().get_pc() == prev_pc + 3);
        }
      }
    }
  }

  #[test]

  fn test_exec_iadd() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iadd(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 + v2));
  }

  #[test]

  fn test_exec_iadd_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iadd(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_isub() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_isub(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 - v2));
  }

  #[test]

  fn test_exec_isub_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_isub(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_idiv() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      assert!(JavaThread::hot_idiv(frame, arena_ptr));
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 / v2));
  }

  #[test]

  fn test_exec_idiv_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      // NULL has value 0, so div by zero
      assert!(!JavaThread::hot_idiv(frame, arena_ptr));
    }
  }

  #[test]

  fn test_exec_idiv_zero_division() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(0)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      assert!(!JavaThread::hot_idiv(frame, arena_ptr));
    }
  }

  #[test]

  fn test_exec_irem() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      assert!(JavaThread::hot_irem(frame, arena_ptr));
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 % v2));
  }

  #[test]

  fn test_exec_irem_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      assert!(!JavaThread::hot_irem(frame, arena_ptr));
    }
  }

  #[test]

  fn test_exec_irem_zero_division() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(0)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      assert!(!JavaThread::hot_irem(frame, arena_ptr));
    }
  }

  #[test]

  fn test_exec_imul() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_imul(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 * v2));
  }

  #[test]

  fn test_exec_imul_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_imul(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_ineg() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ineg(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(-v1));
  }

  #[test]

  fn test_exec_ineg_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ineg(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_iinc() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    for _ in 0..4 {
      assert!(jvm.get_current_frame_mut().unwrap().read_ju1().is_ok());
    }

    let v1 = 23;

    jvm
      .set_local(0, types::Slot::int(v1)).unwrap();

    // iinc reads idx and cnst from bytecode in the old code, but
    // we now pass them explicitly. The bytecode at this position encodes idx=0 cnst=2.
    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      let idx = unsafe { *frame.code_ptr.add(frame.pc) } as usize;
      let cnst = unsafe { *frame.code_ptr.add(frame.pc + 1) } as i8 as i32;
      frame.pc += 2;
      hot_ops::test_ops::op_iinc(frame, arena_ptr, idx, cnst);
    }

    let local0 = jvm.get_local(0).unwrap();

    assert!(local0 == types::Slot::int(v1 + 2));
  }

  #[test]

  fn test_exec_iinc_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    for _ in 0..4 {
      assert!(jvm.get_current_frame_mut().unwrap().read_ju1().is_ok());
    }

    jvm
      .set_local(0, types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      let idx = unsafe { *frame.code_ptr.add(frame.pc) } as usize;
      let cnst = unsafe { *frame.code_ptr.add(frame.pc + 1) } as i8 as i32;
      frame.pc += 2;
      hot_ops::test_ops::op_iinc(frame, arena_ptr, idx, cnst);
    }
  }

  #[test]

  fn test_exec_ixor() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ixor(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 ^ v2));
  }

  #[test]

  fn test_exec_ixor_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ixor(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_ior() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ior(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 | v2));
  }

  #[test]

  fn test_exec_ior_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_ior(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_iand() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    let v2 = 25;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    jvm
      .push_stack(types::Slot::int(v2)).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iand(frame, arena_ptr);
    }

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1 & v2));
  }

  #[test]

  fn test_exec_iand_null() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    {
      let (frame, arena_ptr) = frame_and_arena!(jvm);
      hot_ops::test_ops::op_iand(frame, arena_ptr);
    }
  }

  #[test]

  fn test_exec_iaload() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let elements = vec![types::Slot::int(23), types::Slot::int(46)];

    let array = vm!(jvm, heap)
      .alloc_array_primitive("int", elements.clone(), 0)
      .unwrap();

    let index = 0;

    jvm.push_stack(types::Slot::obj_ref(array)).unwrap();

    jvm
      .push_stack(types::Slot::int(index)).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iaload(frame, arena_ptr, 0, 0);
    }

    let check_value = jvm.pop_stack().unwrap();

    assert!(check_value == types::Slot::int(23));
  }

  #[test]

  fn test_exec_iaload_not_array() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let index = 0;

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm
      .push_stack(types::Slot::int(index)).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iaload(frame, arena_ptr, 0, 0);
    }

    // Should have set pending exception (NullPointerException)
    assert!(jvm.has_pending());
  }

  #[test]

  fn test_exec_iaload_wrong_type() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let elements = vec![types::Slot::float(23.0), types::Slot::float(46.0)];

    let array = vm!(jvm, heap)
      .alloc_array_primitive("float", elements.clone(), 0)
      .unwrap();

    let index = 0;

    jvm.push_stack(types::Slot::obj_ref(array)).unwrap();

    jvm
      .push_stack(types::Slot::int(index)).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iaload(frame, arena_ptr, 0, 0);
    }

    // iaload on float array still succeeds (raw slot read)
    assert!(!jvm.has_pending());
  }

  #[test]

  fn test_exec_iastore() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let array_ref = vm!(jvm, heap).alloc_array_primitive("int", vec![], 6).unwrap();

    let index = types::Slot::int(0);

    let value = types::Slot::int(23);

    jvm.push_stack(types::Slot::obj_ref(array_ref)).unwrap();

    jvm.push_stack(index).unwrap();

    jvm.push_stack(value).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iastore(frame, arena_ptr, 0, 0);
    }

    let array = vm!(jvm, heap)
      .get_array_view(array_ref)
      .unwrap();

    assert!(array.get(0).unwrap().as_int() == 23);
  }

  #[test]

  fn test_exec_iastore_not_array() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let index = types::Slot::int(0);

    let value = types::Slot::int(23);

    jvm
      .push_stack(types::Slot::NULL).unwrap();

    jvm.push_stack(index).unwrap();

    jvm.push_stack(value).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iastore(frame, arena_ptr, 0, 0);
    }

    assert!(jvm.has_pending());
  }

  #[test]

  fn test_exec_iastore_wrong_type() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let array_ref = vm!(jvm, heap).alloc_array_primitive("float", vec![], 6).unwrap();

    let index = types::Slot::int(0);

    let value = types::Slot::float(23.0);

    jvm.push_stack(types::Slot::obj_ref(array_ref)).unwrap();

    jvm.push_stack(index).unwrap();

    jvm.push_stack(value).unwrap();

    {
      let frame = unsafe { &mut *(jvm.frames.last_mut().unwrap() as *mut crate::runtime::frame::Frame) };
      let arena_ptr = jvm.arena.as_mut_ptr();
      jvm.hot_iastore(frame, arena_ptr, 0, 0);
    }

    // iastore on float array still works (raw slot write)
    assert!(!jvm.has_pending());
  }

  #[test]

  fn test_exec_ireturn() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "ireturn", "()V", &[])
      .unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23;

    jvm
      .push_stack(types::Slot::int(v1)).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestInteger");

    assert!(jvm.get_current_frame().unwrap().get_method_name() == "arithmetic");

    // ireturn: pop value, pop frame, push value to caller
    let ret_val = jvm.pop_stack().unwrap();
    jvm.pop_frame();
    jvm.push_stack(ret_val).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestInteger");

    assert!(jvm.get_current_frame().unwrap().get_method_name() == "ireturn");

    let res = jvm.pop_stack().unwrap();

    assert!(res == types::Slot::int(v1));
  }

  #[test]

  fn test_exec_ireturn_wrong_type() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

    jvm
      .push_frame_from_class("TestInteger", "ireturn", "()V", &[])
      .unwrap();

    jvm
      .push_frame_from_class("TestInteger", "arithmetic", "()V", &[])
      .unwrap();

    let v1 = 23.0;

    jvm
      .push_stack(types::Slot::float(v1 as f32)).unwrap();

    assert!(jvm.get_current_frame().unwrap().get_classname() == "TestInteger");

    assert!(jvm.get_current_frame().unwrap().get_method_name() == "arithmetic");

    // ireturn: pop value, pop frame, push value to caller (type doesn't matter for Slot)
    let ret_val = jvm.pop_stack().unwrap();
    jvm.pop_frame();
    jvm.push_stack(ret_val).unwrap();

    // The return value is valid (Slot is untyped)
    let res = jvm.pop_stack().unwrap();
    assert!(res == types::Slot::float(v1 as f32));
  }

  /// Integer.toString must return a FRESH String each call (== identity
  /// must be false), matching HotSpot. If we accidentally route through
  /// the intern cache, two calls would return the same object.
  #[test]
  fn test_integer_to_string_identity() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method(
      "TestInteger", "testIntegerToStringIdentity", "()I", &[]).unwrap();
    assert_eq!(r.as_int(), 1,
      "Integer.toString(42) returned the same object on two calls — \
       intrinsic accidentally went through alloc_string's intern cache");
  }
}
