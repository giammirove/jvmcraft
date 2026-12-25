#[cfg(test)]
mod tests {

  use crate::runtime::{jvm::JVM, jvm::vm, jvm::vm_mut, types};

  #[test]

  fn test_exec_instanceof() {
    // positive test
    {
      let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

      jvm
        .push_frame_from_class("TestGeneral", "_instanceof", "()I", &[])
        .unwrap();

      // Advance PC to the instanceof operand index (past opcode byte at pc=4)
      jvm.get_current_frame_mut().unwrap().pc = 5;

      let string_obj = vm!(jvm, heap).alloc_string( vm_mut!(jvm, class_loader), "wow").unwrap();

      jvm.push_stack(types::Slot::obj_ref(string_obj)).unwrap();

      assert!(jvm.exec_instanceof().is_none());

      let result = jvm.pop_ioperand().unwrap();

      assert!(result == 1);
    }

    // negative test
    {
      let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();

      jvm
        .push_frame_from_class("TestGeneral", "_instanceof", "()I", &[])
        .unwrap();

      // Advance PC to the instanceof operand index (past opcode byte at pc=4)
      jvm.get_current_frame_mut().unwrap().pc = 5;

      let array_obj = vm!(jvm, heap).alloc_array_primitive("int", vec![], 0).unwrap();

      jvm.push_stack(types::Slot::obj_ref(array_obj)).unwrap();

      assert!(jvm.exec_instanceof().is_none());

      let result = jvm.pop_ioperand().unwrap();

      assert!(result == 0);
    }
  }

  #[test]

  fn test_exec_instanceof_inheritance() {
    let mut jvm = JVM::mock("tests/classes/", vec![], false).unwrap();
    let result = jvm.call_and_resolve_method("TestGeneral", "_instanceof_inheritance", "()I", &[]).unwrap();
    assert_eq!(result.as_int(), 1, "_instanceof_inheritance should return 1");
  }
}
