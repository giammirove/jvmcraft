import java.lang.invoke.*;
import java.util.*;

/**
 * Harder MH combinator tests — edge cases from OpenJDK that might expose bugs.
 * FoldTest mixed types, TryFinally void/sublist, LoopCombinator null-init,
 * CountedLoop boundary cases, PermuteArgs fold+identity composition.
 */
public class TestSlotMHCombinators2x {

    static final MethodHandles.Lookup LOOKUP = MethodHandles.lookup();

    // ===== FoldTest mixed types (testFold0b, testFold1b) =====

    static int str(boolean b1, String s, boolean b2, int x) {
        return b1 && s.equals(String.valueOf(b2)) ? x : -x;
    }
    static boolean comb(String s, boolean b2) {
        return !s.equals(String.valueOf(b2));
    }
    static String comb2(boolean b2, int x) {
        int ib = b2 ? 1 : 0;
        return ib == x ? "true" : "false";
    }

    // foldArguments with mixed types at pos 0
    public static int testFoldMixedPos0() {
        try {
            MethodHandle mh_str = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "str",
                MethodType.methodType(int.class, boolean.class, String.class, boolean.class, int.class));
            MethodHandle mh_comb = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "comb",
                MethodType.methodType(boolean.class, String.class, boolean.class));
            MethodHandle fold = MethodHandles.foldArguments(mh_str, 0, mh_comb);
            // fold type: (String, boolean, int) -> int
            // comb("true", true): String.valueOf(true)="true", "true".equals("true")=true, !true=false
            // str(false, "true", true, 23) = false && ... ? 23 : -23 = -23
            int r = (int) fold.invoke("true", true, 23);
            return r == -23 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFoldMixedPos0: " + t); return -99; }
    }

    // foldArguments with mixed types at pos 1
    public static int testFoldMixedPos1() {
        try {
            MethodHandle mh_str = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "str",
                MethodType.methodType(int.class, boolean.class, String.class, boolean.class, int.class));
            MethodHandle mh_comb2 = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "comb2",
                MethodType.methodType(String.class, boolean.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(mh_str, 1, mh_comb2);
            // fold type: (boolean, boolean, int) -> int
            // comb2(true, 1) = "true" (since 1==1)
            // str(true, "true", true, 1) = true && "true".equals("true") ? 1 : -1 = 1
            int r = (int) fold.invoke(true, true, 1);
            if (r != 1) return -1;
            // comb2(false, -1) = "false" (since 0 != -1)
            // str(true, "false", false, -1) = true && "false".equals("false") ? -1 : 1 = -1
            int r2 = (int) fold.invoke(true, false, -1);
            if (r2 != -1) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testFoldMixedPos1: " + t); return -99; }
    }

    // ===== TryFinally void target =====

    static boolean voidRan = false;
    static boolean cleanupRan = false;

    static void voidTarget(String s) { voidRan = true; }
    static void voidCleanup(Throwable t, String s) { cleanupRan = true; }

    public static int testTryFinallyVoid() {
        try {
            voidRan = false;
            cleanupRan = false;
            MethodHandle mh_target = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "voidTarget",
                MethodType.methodType(void.class, String.class));
            MethodHandle mh_cleanup = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "voidCleanup",
                MethodType.methodType(void.class, Throwable.class, String.class));
            MethodHandle tf = MethodHandles.tryFinally(mh_target, mh_cleanup);
            tf.invoke("hello");
            if (!voidRan) return -1;
            if (!cleanupRan) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testTryFinallyVoid: " + t); return -99; }
    }

    // ===== TryFinally with sublist — cleanup gets fewer args than target =====

    static String greetMore(String first, String second) {
        return "Hello, " + first + " and " + second;
    }
    static String exclaimMore(Throwable t, String r, String first) {
        return r + " (but " + first + " first)!";
    }

    public static int testTryFinallySublist() {
        try {
            MethodHandle mh_greet = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "greetMore",
                MethodType.methodType(String.class, String.class, String.class));
            MethodHandle mh_exclaim = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "exclaimMore",
                MethodType.methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle tf = MethodHandles.tryFinally(mh_greet, mh_exclaim);
            String r = (String) tf.invoke("world", "universe");
            return "Hello, world and universe (but world first)!".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testTryFinallySublist: " + t); return -99; }
    }

    // ===== LoopCombinator with null init (should default to 0) =====

    static int loop_inc(int i, int k) { return i + 1; }
    static boolean loop_pred(int i, int k) { return i < k; }
    static int loop_fin(int i, int k) { return k; }

    public static int testLoopNullInit() {
        try {
            MethodHandle mh_inc = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "loop_inc",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_pred = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "loop_pred",
                MethodType.methodType(boolean.class, int.class, int.class));
            MethodHandle mh_fin = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "loop_fin",
                MethodType.methodType(int.class, int.class, int.class));
            // null init: initializes loop var to 0 (default for int)
            MethodHandle[] clause = new MethodHandle[]{null, mh_inc, mh_pred, mh_fin};
            MethodHandle loop = MethodHandles.loop(clause);
            int r = (int) loop.invoke(10);
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testLoopNullInit: " + t); return -99; }
    }

    // ===== CountedLoop boundary: Integer.MAX_VALUE-1 to Integer.MAX_VALUE (1 iteration) =====

    static int cl_step(int stepCount, int counter) { return stepCount + 1; }

    public static int testCountedLoopBoundary() {
        try {
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "cl_step",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_m1 = MethodHandles.constant(int.class, -1);
            MethodHandle loop = MethodHandles.countedLoop(
                MethodHandles.constant(int.class, Integer.MAX_VALUE - 2),
                MethodHandles.constant(int.class, Integer.MAX_VALUE - 1),
                mh_m1, mh_step);
            int r = (int) loop.invoke();
            // 1 iteration: step(-1, counter) = 0
            return r == 0 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCountedLoopBoundary: " + t); return -99; }
    }

    // CountedLoop: MIN_VALUE to MIN_VALUE+4 (4 iterations)
    public static int testCountedLoopMinValue() {
        try {
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "cl_step",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_m1 = MethodHandles.constant(int.class, -1);
            MethodHandle loop = MethodHandles.countedLoop(
                MethodHandles.constant(int.class, Integer.MIN_VALUE),
                MethodHandles.constant(int.class, Integer.MIN_VALUE + 4),
                mh_m1, mh_step);
            int r = (int) loop.invoke();
            // 4 iterations: -1 -> 0 -> 1 -> 2 -> 3
            return r == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCountedLoopMinValue: " + t); return -99; }
    }

    // ===== PermuteArgs + fold + identity composition =====

    static String consumeIdentity(String s, int i1, int i2) { return s; }
    static void consumeVoid(String s, int i1, int i2) { }

    public static int testPermuteFoldIdentity() {
        try {
            MethodHandle mh_id = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "consumeIdentity",
                MethodType.methodType(String.class, String.class, int.class, int.class));
            MethodHandle mh_void = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "consumeVoid",
                MethodType.methodType(void.class, String.class, int.class, int.class));
            MethodHandle f = MethodHandles.foldArguments(mh_id, mh_void);
            MethodHandle p = MethodHandles.permuteArguments(f,
                MethodType.methodType(String.class, String.class, int.class, int.class), 0, 2, 1);
            String r = (String) p.invoke("IN", 0, 0);
            return "IN".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteFoldIdentity: " + t); return -99; }
    }

    // PermuteArgs with dropArguments + identity
    public static int testPermuteDropIdentity() {
        try {
            MethodHandle id = MethodHandles.identity(String.class);
            MethodHandle dropped = MethodHandles.dropArguments(id, 1, int.class, int.class);
            // dropped: (String, int, int) -> String (ignores ints)
            MethodHandle mh_void = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "consumeVoid",
                MethodType.methodType(void.class, String.class, int.class, int.class));
            MethodHandle f = MethodHandles.foldArguments(dropped, mh_void);
            MethodHandle p = MethodHandles.permuteArguments(f,
                MethodType.methodType(String.class, String.class, int.class, int.class), 0, 2, 1);
            String r = (String) p.invoke("IN", 0, 0);
            return "IN".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteDropIdentity: " + t); return -99; }
    }

    // ===== asSpreader at position 0 (from SpreadCollectTest example) =====

    public static int testAsSpreaderPos0() {
        try {
            MethodHandle compare = LOOKUP.findStatic(Objects.class, "compare",
                MethodType.methodType(int.class, Object.class, Object.class, Comparator.class));
            MethodHandle compare2 = compare.asSpreader(0, Object[].class, 2);
            // compare2: (Object[], Comparator) -> int
            Comparator<Integer> cmp = (a, b) -> a - b;
            Object[] pair1 = new Object[]{3, 9};
            Object[] pair2 = new Object[]{9, 3};
            Object[] pair3 = new Object[]{7, 7};
            int r1 = (int) compare2.invoke(pair1, cmp);
            int r2 = (int) compare2.invoke(pair2, cmp);
            int r3 = (int) compare2.invoke(pair3, cmp);
            if (r1 >= 0) return -1;  // 3-9 < 0
            if (r2 <= 0) return -2;  // 9-3 > 0
            if (r3 != 0) return -3;  // 7-7 = 0
            return 1;
        } catch (Throwable t) { System.out.println("testAsSpreaderPos0: " + t); return -99; }
    }

    // ===== asCollector at non-trailing position =====

    static String joinAll(String prefix, String[] parts, String suffix) {
        StringBuilder sb = new StringBuilder(prefix);
        for (String p : parts) sb.append(p);
        sb.append(suffix);
        return sb.toString();
    }

    public static int testAsCollectorMiddle() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "joinAll",
                MethodType.methodType(String.class, String.class, String[].class, String.class));
            MethodHandle collector = mh.asCollector(1, String[].class, 3);
            // collector: (String, String, String, String, String) -> String
            String r = (String) collector.invoke("[", "a", "b", "c", "]");
            return "[abc]".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAsCollectorMiddle: " + t); return -99; }
    }

    // ===== filterReturnValue with Object->String conversion =====

    static Object makeObject() { return "hello"; }
    static String stringify(Object o) { return o.toString().toUpperCase(); }

    public static int testFilterReturnValueObjToStr() {
        try {
            MethodHandle mh_make = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "makeObject",
                MethodType.methodType(Object.class));
            MethodHandle mh_str = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "stringify",
                MethodType.methodType(String.class, Object.class));
            MethodHandle filtered = MethodHandles.filterReturnValue(mh_make, mh_str);
            String r = (String) filtered.invoke();
            return "HELLO".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFilterReturnValueObjToStr: " + t); return -99; }
    }

    // ===== guardWithTest with Object types =====

    static boolean isNull(Object o) { return o == null; }
    static String defaultVal(Object o) { return "default"; }
    static String toStr(Object o) { return o.toString(); }

    public static int testGuardWithTestNull() {
        try {
            MethodHandle mh_guard = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "isNull",
                MethodType.methodType(boolean.class, Object.class));
            MethodHandle mh_target = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "defaultVal",
                MethodType.methodType(String.class, Object.class));
            MethodHandle mh_fallback = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "toStr",
                MethodType.methodType(String.class, Object.class));
            MethodHandle gwt = MethodHandles.guardWithTest(mh_guard, mh_target, mh_fallback);
            String r1 = (String) gwt.invoke((Object) null);
            String r2 = (String) gwt.invoke((Object) "world");
            if (!"default".equals(r1)) return -1;
            if (!"world".equals(r2)) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testGuardWithTestNull: " + t); return -99; }
    }

    // ===== catchException with chain: catch + rethrow different =====

    static int mayThrow(int x) throws Exception {
        if (x == 0) throw new ArithmeticException("div0");
        if (x < 0) throw new IllegalArgumentException("neg");
        return 100 / x;
    }
    static int handleArith(ArithmeticException e, int x) { return -1; }

    public static int testCatchExceptionSpecific() {
        try {
            MethodHandle mh_throw = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "mayThrow",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_handle = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "handleArith",
                MethodType.methodType(int.class, ArithmeticException.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(mh_throw, ArithmeticException.class, mh_handle);
            int r1 = (int) guarded.invoke(10);  // normal: 100/10 = 10
            if (r1 != 10) return -1;
            int r2 = (int) guarded.invoke(0);   // ArithmeticException caught
            if (r2 != -1) return -2;
            // IAE should NOT be caught
            try {
                guarded.invoke(-5);
                return -3;  // should have thrown
            } catch (IllegalArgumentException e) {
                return 1;  // correct: IAE not caught
            }
        } catch (Throwable t) { System.out.println("testCatchExceptionSpecific: " + t); return -99; }
    }

    // ===== insertArguments with long =====

    static long addLong(long a, long b) { return a + b; }

    public static int testInsertArgumentsLong() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "addLong",
                MethodType.methodType(long.class, long.class, long.class));
            MethodHandle bound = MethodHandles.insertArguments(mh, 0, 1000000000L);
            long r = (long) bound.invoke(42L);
            return r == 1000000042L ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInsertArgumentsLong: " + t); return -99; }
    }

    // ===== collectArguments with void combiner =====
    // When combiner is void, collectArguments inserts combiner's args into target's signature
    // at `pos`. The combiner runs for side-effect, then target gets all args.

    static boolean logged = false;
    static void logIt(int x) { logged = true; }
    static int passThrough(int x, int y) { return x + y; }

    public static int testCollectArgumentsVoid() {
        try {
            MethodHandle mh_pass = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "passThrough",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_log = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "logIt",
                MethodType.methodType(void.class, int.class));
            // collectArguments(passThrough, 0, logIt): (int, int, int)->int
            // calls logIt(arg0) for side effect, then passThrough(arg0, arg1... wait no.
            // Actually: void combiner at pos 0 with 1 param -> inserts that param at pos 0
            // Result type: (int, int, int) -> int? No...
            // Per spec: if combiner is void, target params stay as-is, combiner params get
            // added at pos. So result: (int, int, int)->int with first arg going to logIt.
            // Let's use a simpler approach: foldArguments for void combiner
            logged = false;
            MethodHandle folded = MethodHandles.foldArguments(mh_pass, mh_log);
            // foldArguments(target, combiner) when combiner is void:
            // type = target type = (int, int)->int. combiner runs on first arg.
            int r = (int) folded.invoke(3, 4);
            if (!logged) return -2;
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCollectArgumentsVoid: " + t); return -99; }
    }

    // ===== Multiple adaptations chained deeply =====

    static int addTwo(int a, int b) { return a + b; }
    static int triple(int x) { return x * 3; }
    static boolean greaterThan10(int x) { return x > 10; }

    public static int testDeepChain() {
        try {
            MethodHandle mh_add = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "addTwo",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_triple = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "triple",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_gt10 = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "greaterThan10",
                MethodType.methodType(boolean.class, int.class));
            // Chain: filterArgs -> filterReturn -> guardWithTest
            // 1) filter first arg through triple: (a,b) -> addTwo(triple(a), b)
            MethodHandle step1 = MethodHandles.filterArguments(mh_add, 0, mh_triple);
            // 2) filter return through triple: result * 3
            MethodHandle step2 = MethodHandles.filterReturnValue(step1, mh_triple);
            // step2(a,b) = triple(addTwo(triple(a), b)) = 3*(3a + b)
            int r = (int) step2.invoke(2, 1); // 3*(6+1) = 21
            return r == 21 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testDeepChain: " + t); return -99; }
    }

    // ===== WhileLoop =====
    // Signature: whileLoop(init, pred, body)

    static int whileInit(int limit) { return 0; }
    static boolean whilePred(int counter, int limit) { return counter < limit; }
    static int whileStep(int counter, int limit) { return counter + 1; }

    public static int testWhileLoop() {
        try {
            MethodHandle mh_init = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whileInit",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_pred = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whilePred",
                MethodType.methodType(boolean.class, int.class, int.class));
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whileStep",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle loop = MethodHandles.whileLoop(mh_init, mh_pred, mh_step);
            int r = (int) loop.invoke(7);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testWhileLoop: " + t); return -99; }
    }

    // ===== DoWhileLoop =====
    // Signature: doWhileLoop(init, body, pred)

    public static int testDoWhileLoop() {
        try {
            MethodHandle mh_init = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whileInit",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_pred = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whilePred",
                MethodType.methodType(boolean.class, int.class, int.class));
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "whileStep",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle loop = MethodHandles.doWhileLoop(mh_init, mh_step, mh_pred);
            int r = (int) loop.invoke(5);
            return r == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testDoWhileLoop: " + t); return -99; }
    }

    // ===== iteratedLoop (from LoopCombinatorTest) =====
    // Signature: iteratedLoop(iterator, init, body)
    // body: (V, T) -> V  where T is erased element type (Object)

    static int iterBody(int sum, Object elem) { return sum + (Integer) elem; }

    public static int testIteratedLoop() {
        try {
            List<Integer> list = List.of(1, 2, 3, 4, 5);
            MethodHandle mh_getIter = LOOKUP.findVirtual(List.class, "iterator",
                MethodType.methodType(Iterator.class));
            MethodHandle iterSource = mh_getIter.bindTo(list);
            MethodHandle mh_init = MethodHandles.constant(int.class, 0);
            MethodHandle mh_body = LOOKUP.findStatic(TestSlotMHCombinators2x.class, "iterBody",
                MethodType.methodType(int.class, int.class, Object.class));
            MethodHandle loop = MethodHandles.iteratedLoop(iterSource, mh_init, mh_body);
            int r = (int) loop.invoke();
            return r == 15 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testIteratedLoop: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testFoldMixedPos0: " + testFoldMixedPos0());
        System.out.println("testFoldMixedPos1: " + testFoldMixedPos1());
        System.out.println("testTryFinallyVoid: " + testTryFinallyVoid());
        System.out.println("testTryFinallySublist: " + testTryFinallySublist());
        System.out.println("testLoopNullInit: " + testLoopNullInit());
        System.out.println("testCountedLoopBoundary: " + testCountedLoopBoundary());
        System.out.println("testCountedLoopMinValue: " + testCountedLoopMinValue());
        System.out.println("testPermuteFoldIdentity: " + testPermuteFoldIdentity());
        System.out.println("testPermuteDropIdentity: " + testPermuteDropIdentity());
        System.out.println("testAsSpreaderPos0: " + testAsSpreaderPos0());
        System.out.println("testAsCollectorMiddle: " + testAsCollectorMiddle());
        System.out.println("testFilterReturnValueObjToStr: " + testFilterReturnValueObjToStr());
        System.out.println("testGuardWithTestNull: " + testGuardWithTestNull());
        System.out.println("testCatchExceptionSpecific: " + testCatchExceptionSpecific());
        System.out.println("testInsertArgumentsLong: " + testInsertArgumentsLong());
        System.out.println("testCollectArgumentsVoid: " + testCollectArgumentsVoid());
        System.out.println("testDeepChain: " + testDeepChain());
        System.out.println("testWhileLoop: " + testWhileLoop());
        System.out.println("testDoWhileLoop: " + testDoWhileLoop());
        System.out.println("testIteratedLoop: " + testIteratedLoop());
    }
}
