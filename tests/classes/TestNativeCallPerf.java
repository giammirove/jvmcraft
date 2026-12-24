/**
 * Microbenchmark for native-method dispatch.
 *
 * Each iteration calls Math.sqrt and Object.hashCode — two natives that are
 * built-in handlers in our JVM, NOT loaded through System.load. Before
 * commit 5661a1b, call_native gated try_jni_dispatch behind a JNA prefix
 * check; after 5661a1b the gate was removed and every native call paid for
 * a find_symbol miss (~10 dlsym lookups, no negative cache). Phase 2 Fix B
 * restores the gate so built-in natives skip find_symbol entirely.
 *
 * Verified via Rust harness in src/vm_tests/perf_nativecall.rs.
 */
public class TestNativeCallPerf {

  /** Returns the iteration count to confirm the loop ran to completion. */
  public static int testNativeCallLoop(int n) {
    long acc = 0;
    Object o = new Object();
    for (int i = 0; i < n; i++) {
      acc += (long) Math.sqrt((double) i);
      acc += o.hashCode();
    }
    // Use acc to prevent dead-code elimination; consumer reads via return.
    return (int) (acc & 0xFFFF) ^ n;
  }
}
