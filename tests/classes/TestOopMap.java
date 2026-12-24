// Regression fixtures for the precise GC oop-map (GenerateOopMap) analyzer.
//
// Two methods reproduce the two distinct under-approximation bugs the copying
// collector's STW_MISSED_ROOT detector surfaced from a live Minecraft run —
// both would strand a live reference in a from-space object (missed root →
// dangling pointer after the from-space is freed → wild-ref SIGSEGV):
//
//  1. conversions(): uses the numeric conversion bytecodes (notably f2d and
//     d2l) that the analyzer had mis-grouped / omitted. A missing/wrong stack
//     effect there made the abstract interpreter `got_error` at that bytecode
//     and mark the ENTIRE rest of the method unreachable → zero precise roots.
//     A reference local (`keep`) is held live ACROSS the conversions so, if the
//     method went unreachable, the detector/test would see `keep` dropped.
//
//  2. localsAssignedInTry(): a reference local first assigned INSIDE a
//     try-block and read AFTER it. HotSpot merges live locals into the handler
//     at every trappable bci (do_exception_edge); the analyzer previously
//     pre-seeded handlers with method-ENTRY locals only, so a local assigned
//     inside the try was UNINIT in the handler state and the merge back into
//     the main flow downgraded it to a non-ref → missed root.
public class TestOopMap {

    static double conversions(float a, float b, int keepLen) {
        // A live reference local held across all the float/double conversions.
        int[] keep = new int[keepLen];
        // Straight-line conversions in the ENTRY block. A wrong/missing stack
        // effect for any of these makes the abstract interpreter `got_error`
        // mid-block, so the entry block never merges its exit state into the
        // branch target below → that target block becomes unreachable
        // (oop_map_at → None). This is the exact dsq.a failure mode (the f2d
        // block died, taking every later VoxelShape local with it).
        double da = (double) a;        // f2d
        double db = (double) b;        // f2d
        long   la = (long) da;         // d2l
        double dc = (double) la;       // l2d
        long   lb = (long) db;         // d2l
        double sum = da + db + dc + (double) lb;
        // A branch: the `then` and `join` blocks are reached ONLY by merging the
        // entry block's exit state. `keep` is read in the join block, so if the
        // entry block died at a conversion, the join is unreachable and `keep`
        // is lost.
        if (sum > 0.0) {
            sum += 1.0;
        }
        return sum + keep.length;
    }

    static String localsAssignedInTry(int mode) {
        String result = "init";
        try {
            // These reference locals are FIRST assigned inside the try-block.
            String a = "a-" + mode;
            String b = a.concat("-b");
            Object c = new Object();
            // A trappable call (charAt can throw) between the assignments and
            // the use, giving the handler an exception edge that must carry
            // a/b/c as live locals.
            char ch = b.charAt(0);
            result = a + b + c.hashCode() + ch;
        } catch (RuntimeException e) {
            // Handler: the merge of this block back into the return path must
            // not clobber a/b/c's ref-ness at the throwing bcis.
            result = "caught:" + e.getMessage();
        }
        return result;
    }

    public static void main(String[] args) {
        System.out.println(conversions(1.5f, 2.5f, 4));
        System.out.println(localsAssignedInTry(7));
    }
}
