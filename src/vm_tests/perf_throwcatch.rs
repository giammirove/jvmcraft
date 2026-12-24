//! Throw/catch perf reproducer.
//!
//! Times a tight loop that throws and catches NullPointerException: allocating
//! the throwable, recording its backtrace and finding the handler. Not asserted
//! as a pass/fail threshold because absolute wall time depends on hardware.
//!
//! Run as:
//!   cargo test --release runtime::test_perf_throwcatch -- --nocapture

#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, types};

  fn make_jvm() -> JVM {
    JVM::mock("tests/classes/", vec![], true).unwrap()
  }

  #[test]
  fn perf_throw_catch_npe_loop() {
    let mut jvm = make_jvm();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let n: i32 = 10_000;
    let start = std::time::Instant::now();
    let r = jvm
      .call_and_resolve_method(
        "TestThrowCatchPerf",
        "testThrowCatchNpeLoop",
        "(I)I",
        &[types::Slot::int(n)],
      )
      .unwrap();
    let elapsed = start.elapsed();

    let caught = r.as_int();
    assert_eq!(caught, n, "loop must run to completion (caught {} of {})", caught, n);
    eprintln!(
      "[PERF] throw_catch_npe_loop n={} caught={} elapsed={:?}",
      n, caught, elapsed
    );
  }
}
