//! Ints and longs whose value is a heap address survive a collection unchanged
//! (tests/classes/TestIntsLikeAddresses.java).

#[cfg(test)]
mod tests {
  use crate::runtime::jvm::JVM;
  use crate::runtime::types::Slot;

  /// With this heap the objects that move are at the addresses the class looks at.
  const HEAP: &str = "-Xmx192m -Xms96m";

  #[test]
  fn test_ints_like_addresses() {
    // The heap is sized once: run this test in a process with it.
    let options = std::env::var("VM_OPTIONS").unwrap_or_default();
    if !options.ends_with(HEAP) {
      let name = std::thread::current().name().unwrap().to_string();
      let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--test-threads=1"]).env("VM_OPTIONS", format!("{options} {HEAP}")).status().unwrap();
      assert!(status.success());
      return;
    }
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestIntsLikeAddresses", "run", "()I", &[]).unwrap();
    assert_eq!(r, Slot::int(0));
  }
}
