/**
 * Microbenchmark fixture for the throw/catch hot path.
 *
 * Mirrors what real JDK code does in many places (Integer.parseInt, lookup
 * tables, lazy init guards): throw an exception that's immediately caught
 * and discarded.
 *
 * Run by src/vm_tests/perf_throwcatch.rs.
 */
public class TestThrowCatchPerf {

  /**
   * Tight loop of NPE throw+catch. Returns the iteration count so the
   * Rust harness can verify the loop ran to completion.
   */
  public static int testThrowCatchNpeLoop(int n) {
    int caught = 0;
    Object alwaysNull = null;
    for (int i = 0; i < n; i++) {
      try {
        // Trigger an NPE through getfield-on-null path.
        @SuppressWarnings("unused")
        int x = alwaysNull.hashCode();
      } catch (NullPointerException e) {
        caught++;
      }
    }
    return caught;
  }
}
