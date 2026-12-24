// Regression guard for DISPATCH_RESIDENT_PLAN Steps 3-4: with invoke/return
// resident in the dispatch loop, recursive calls grow ONLY the frames Vec
// (no native-stack recursion to self-limit). The hot cached push MUST throw
// a catchable StackOverflowError before the fixed-capacity FrameStack fills
// and reallocates (which would invalidate the resident *mut Frame -> UB).
// Each method returns 1 iff a StackOverflowError was caught.
public class TestResidentRecursion {

    static int sRecurse(int n) { return sRecurse(n + 1) + 1; }  // invokestatic

    int vRecurse(int n) { return vRecurse(n + 1) + 1; }         // invokevirtual

    // Infinite static recursion must surface a catchable SOE.
    public static int testStaticRecursionThrowsSOE() {
        try { sRecurse(0); return 0; }
        catch (StackOverflowError e) { return 1; }
    }

    // Infinite virtual recursion must surface a catchable SOE.
    public static int testVirtualRecursionThrowsSOE() {
        try { new TestResidentRecursion().vRecurse(0); return 0; }
        catch (StackOverflowError e) { return 1; }
    }

    // The VM must keep running after catching SOE — i.e. the stack fully
    // unwound and frames are reusable for a fresh deep call.
    public static int testRecoversAfterSOE() {
        try { sRecurse(0); } catch (StackOverflowError e) { /* unwind */ }
        try { sRecurse(0); return 0; } catch (StackOverflowError e) { return 1; }
    }
}
