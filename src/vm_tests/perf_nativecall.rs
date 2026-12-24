//! Native-call dispatch perf reproducer.
//!
//! Times a tight loop of two native calls per iteration: `Math.sqrt(double)`
//! and `Object.hashCode()`. Both are built-in handlers (NOT loaded via
//! System.load), so before Phase 2 Fix B every call paid for a
//! find_symbol miss (~10 dlsym lookups, no negative cache).
//!
//! Run as:
//!   cargo test --release runtime::test_perf_nativecall -- --nocapture
//!
//! Compares `find_symbol`-gated dispatch vs. direct built-in dispatch.

#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, types};

  fn make_jvm() -> JVM {
    JVM::mock("tests/classes/", vec![], true).unwrap()
  }

  #[test]
  fn perf_native_call_loop() {
    let mut jvm = make_jvm();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();

    let n: i32 = 50_000;
    let start = std::time::Instant::now();
    let r = jvm
      .call_and_resolve_method(
        "TestNativeCallPerf",
        "testNativeCallLoop",
        "(I)I",
        &[types::Slot::int(n)],
      )
      .unwrap();
    let elapsed = start.elapsed();

    // Don't assert exact value; just ensure the loop ran (non-trivial result).
    let v = r.as_int();
    assert_ne!(v, 0, "loop result should be non-zero (loop ran)");
    eprintln!(
      "[PERF] native_call_loop n={} result={:#x} elapsed={:?}",
      n, v, elapsed
    );
  }
}
