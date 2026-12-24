/**
 * Tests the operand-stack invariant for invokevirtual → ireturn round trips,
 * specifically targeting inherited methods (e.g., Enum.ordinal() called on a
 * subclass receiver). This is the exact bytecode shape that NPEs in
 * Minecraft's fbd.a:42:
 *
 *   getstatic   int[]
 *   aload       enum_arg
 *   invokevirtual enum_subclass.ordinal:()I  // resolves to Enum.ordinal()
 *   iaload                                    // reads array[ordinal]
 *
 * If invokevirtual leaves the caller's operand stack short by one slot
 * (return value never pushed, OR pushed at wrong position), iaload reads
 * a stale slot from BELOW the frame's stack window and throws NPE because
 * that slot happens to be 0.
 *
 * Each test method is engineered so a stack-discipline bug produces a
 * specific wrong return value or NPE, distinguishable by the int code.
 */
public class TestInvokeReturnStack {

    private static final int[] TABLE = { 100, 200, 300, 400 };

    /**
     * Direct mimic of fbd.a's bytecode. Compiled to:
     *   getstatic TABLE:[I
     *   aload_0
     *   invokevirtual TestSwitchAxis.ordinal:()I  // inherited from Enum
     *   iaload
     *   ireturn
     *
     * If the IC fast-path on the *second* call mishandles the inherited
     * ordinal() return slot, iaload NPEs (or returns wrong value).
     */
    public static int directOrdinalIaload(TestSwitchAxis a) {
        return TABLE[a.ordinal()];
    }

    /**
     * Drives directOrdinalIaload TWICE back-to-back to populate and then
     * exercise the inline cache. Returns:
     *   1 — both calls returned the expected values (X→100, Y→200).
     *   2 — first call returned wrong value.
     *   3 — second call returned wrong value (IC reuse bug).
     *   4 — caught NPE (the Minecraft bug exactly).
     *   5 — caught any other Throwable.
     */
    public static int testDoubleCall() {
        try {
            int r1 = directOrdinalIaload(TestSwitchAxis.X);
            if (r1 != 100) return 2;
            int r2 = directOrdinalIaload(TestSwitchAxis.Y);
            if (r2 != 200) return 3;
            return 1;
        } catch (NullPointerException npe) {
            return 4;
        } catch (Throwable t) {
            return 5;
        }
    }

    /**
     * Tight loop drives the IC into steady state. Hot-path iaload will
     * NPE if any IC iteration leaves the return slot off by one.
     *   1 — all 1000 iterations returned correctly.
     *   2 — wrong value detected at some iteration.
     *   3 — NPE caught.
     */
    public static int testHotIcLoop() {
        try {
            int sum = 0;
            for (int i = 0; i < 1000; i++) {
                TestSwitchAxis a = (i % 2 == 0) ? TestSwitchAxis.X : TestSwitchAxis.Y;
                int r = directOrdinalIaload(a);
                int expected = (i % 2 == 0) ? 100 : 200;
                if (r != expected) return 2;
                sum += r;
            }
            return (sum > 0) ? 1 : 2;
        } catch (NullPointerException npe) {
            return 3;
        }
    }

    /**
     * Same shape but the invokevirtual result is the SECOND argument to
     * a binary op (not consumed immediately by iaload). This pushes the
     * return-slot bug to a different downstream consumer.
     *
     * Bytecode:
     *   iconst_5
     *   aload_0
     *   invokevirtual ordinal:()I
     *   iadd
     *   ireturn
     *
     *   1 — returns 5+ordinal correctly.
     *   2 — returned wrong sum.
     *   3 — caught Throwable.
     */
    public static int testInheritedIntInBinaryOp() {
        try {
            int r = computeWithOrdinal(TestSwitchAxis.Y);
            return (r == 5 + 1) ? 1 : 2;
        } catch (Throwable t) {
            return 3;
        }
    }

    private static int computeWithOrdinal(TestSwitchAxis a) {
        return 5 + a.ordinal();
    }

    /**
     * Cat-2 return shape. invokevirtual on inherited Long.longValue()
     * returns a long (2 slots). Use it inside larithmetic to detect
     * misalignment.
     *
     *   1 — correct.
     *   2 — wrong value.
     *   3 — Throwable.
     */
    public static int testInheritedLongReturn() {
        try {
            Long v = Long.valueOf(42L);
            long r = v.longValue() + 100L;
            return (r == 142L) ? 1 : 2;
        } catch (Throwable t) {
            return 3;
        }
    }

    /**
     * Reference return shape via inherited Object.toString(). The String
     * return value is consumed by a getfield-like access (charAt).
     *   1 — correct.
     *   2 — wrong value.
     *   3 — Throwable.
     */
    public static int testInheritedRefReturn() {
        try {
            TestSwitchAxis a = TestSwitchAxis.X;
            String s = a.toString();
            if (s == null || s.length() == 0) return 2;
            char c = s.charAt(0);
            return (c == 'X') ? 1 : 2;
        } catch (Throwable t) {
            return 3;
        }
    }
}
