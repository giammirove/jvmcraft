#[cfg(test)]
mod tests {
  use crate::runtime::types::ElemType;

  #[test]
  fn test_elem_type_sizes() {
    for (name, elem, len, slots) in [
      ("[Z", ElemType::Boolean, 13, 4), ("[B", ElemType::Byte, 12, 3), ("[C", ElemType::Char, 2, 2),
      ("[S", ElemType::Short, 3, 3), ("[I", ElemType::Int, 3, 3), ("[F", ElemType::Float, 1, 2),
      ("[J", ElemType::Long, 3, 5), ("[D", ElemType::Double, 0, 2),
      ("[Ljava/lang/String;", ElemType::Ref, 4, 4), ("[[B", ElemType::Ref, 1, 2),
    ] {
      assert_eq!(ElemType::of_array_name(name), Some(elem));
      assert_eq!(elem.array_slots(len), slots, "{name} x {len}");
    }
    assert_eq!(ElemType::of_array_name("java/lang/String"), None);
  }
}
