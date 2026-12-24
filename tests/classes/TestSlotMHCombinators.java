import java.lang.invoke.*;
import java.util.*;

/**
 * MH combinator tests adapted from OpenJDK test/jdk/java/lang/invoke/
 * Sources: FoldTest, FilterArgumentsTest, DropArgumentsTest, TryFinallyTest,
 *          PermuteArgsReturnVoidTest, ConstantIdentityMHTest, CountedLoopIterationCountsTest,
 *          SpreadCollectTest, LoopCombinatorTest
 */
public class TestSlotMHCombinators {

    static final MethodHandles.Lookup LOOKUP = MethodHandles.lookup();

    // ===== FoldArguments (from FoldTest.java) =====

    static int adder(int a, int b, int c) { return a + b + c; }
    static int adder1(int a, int b) { return a + b; }
    static int multer(int x, int q, int r, int s) { return x * q * r * s; }

    // foldArguments at position 0: fold = multer(adder(a,b,c), a, b, c)
    public static int testFold0a() {
        try {
            MethodHandle mh_adder = LOOKUP.findStatic(TestSlotMHCombinators.class, "adder",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            MethodHandle mh_multer = LOOKUP.findStatic(TestSlotMHCombinators.class, "multer",
                MethodType.methodType(int.class, int.class, int.class, int.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(mh_multer, 0, mh_adder);
            int result = (int) fold.invoke(3, 4, 5);
            // adder(3,4,5)=12, multer(12,3,4,5)=720
            return result == 720 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // foldArguments at position 1
    public static int testFold1a() {
        try {
            MethodHandle mh_adder1 = LOOKUP.findStatic(TestSlotMHCombinators.class, "adder1",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_multer = LOOKUP.findStatic(TestSlotMHCombinators.class, "multer",
                MethodType.methodType(int.class, int.class, int.class, int.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(mh_multer, 1, mh_adder1);
            int result = (int) fold.invoke(3, 4, 5);
            // adder1(4,5)=9, multer(3,9,4,5)=540
            return result == 540 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== FilterArguments (from FilterArgumentsTest.java) =====

    static String filterA(String s) { return s.toUpperCase(); }
    static int filterB(int v) { return v * 2; }
    static String target_ABC(String s, int i) { return s + ":" + i; }

    // filterArguments applies filters before calling the target
    public static int testFilterArgs() {
        try {
            MethodHandle mh_target = LOOKUP.findStatic(TestSlotMHCombinators.class, "target_ABC",
                MethodType.methodType(String.class, String.class, int.class));
            MethodHandle mh_filterA = LOOKUP.findStatic(TestSlotMHCombinators.class, "filterA",
                MethodType.methodType(String.class, String.class));
            MethodHandle mh_filterB = LOOKUP.findStatic(TestSlotMHCombinators.class, "filterB",
                MethodType.methodType(int.class, int.class));
            MethodHandle filtered = MethodHandles.filterArguments(mh_target, 0, mh_filterA, mh_filterB);
            String r = (String) filtered.invoke("hello", 5);
            return "HELLO:10".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // filterArguments at position 1 only
    public static int testFilterArgsPos1() {
        try {
            MethodHandle mh_target = LOOKUP.findStatic(TestSlotMHCombinators.class, "target_ABC",
                MethodType.methodType(String.class, String.class, int.class));
            MethodHandle mh_filterB = LOOKUP.findStatic(TestSlotMHCombinators.class, "filterB",
                MethodType.methodType(int.class, int.class));
            MethodHandle filtered = MethodHandles.filterArguments(mh_target, 1, mh_filterB);
            String r = (String) filtered.invoke("hello", 5);
            return "hello:10".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== DropArguments (from DropArgumentsTest.java) =====

    // dropArguments: insert ignored params
    public static int testDropArgs() {
        try {
            MethodHandle cat = LOOKUP.findVirtual(String.class, "concat",
                MethodType.methodType(String.class, String.class));
            // drop int at position 1: (String, int, String) -> String
            MethodHandle dropped = MethodHandles.dropArguments(cat, 1, int.class);
            String r = (String) dropped.invoke("Hello", 999, " World");
            return "Hello World".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // dropArgumentsToMatch: pad target to match a bigger signature
    public static int testDropArgsToMatch() {
        try {
            MethodHandle cat = LOOKUP.findVirtual(String.class, "concat",
                MethodType.methodType(String.class, String.class));
            MethodType bigType = cat.type().insertParameterTypes(0, String.class, String.class, int.class);
            MethodHandle d0 = MethodHandles.dropArgumentsToMatch(cat, 0, bigType.parameterList(), 3);
            String r = (String) d0.invokeExact("m", "n", 1, "x", "y");
            return "xy".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== PermuteArguments (from PermuteArgsReturnVoidTest.java) =====

    static String consumeIdentity(String s, int i1, int i2) { return s; }

    public static int testPermuteArgs() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "consumeIdentity",
                MethodType.methodType(String.class, String.class, int.class, int.class));
            // swap the two int args
            MethodHandle permuted = MethodHandles.permuteArguments(mh,
                MethodType.methodType(String.class, String.class, int.class, int.class), 0, 2, 1);
            String r = (String) permuted.invoke("IN", 10, 20);
            return "IN".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // permuteArguments: duplicate an argument
    static int add3(int a, int b, int c) { return a + b + c; }

    public static int testPermuteDuplicate() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "add3",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            // (x, y) -> add3(x, y, x) = 2x + y
            MethodHandle dup = MethodHandles.permuteArguments(mh,
                MethodType.methodType(int.class, int.class, int.class), 0, 1, 0);
            int r = (int) dup.invoke(3, 4);
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== TryFinally (from TryFinallyTest.java) =====

    static String greet(String whom) { return "Hello, " + whom; }
    static String exclaim(Throwable t, String r, String whom) { return r + "!"; }

    public static int testTryFinally() {
        try {
            MethodHandle mh_greet = LOOKUP.findStatic(TestSlotMHCombinators.class, "greet",
                MethodType.methodType(String.class, String.class));
            MethodHandle mh_exclaim = LOOKUP.findStatic(TestSlotMHCombinators.class, "exclaim",
                MethodType.methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle hello = MethodHandles.tryFinally(mh_greet, mh_exclaim);
            String r = (String) hello.invoke("world");
            return "Hello, world!".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // tryFinally where target throws — cleanup still runs
    static String throwingTarget(String s) throws Exception { throw new RuntimeException("boom"); }
    static String catchCleanup(Throwable t, String r, String s) { return "caught:" + s; }

    public static int testTryFinallyWithException() {
        try {
            MethodHandle mh_throw = LOOKUP.findStatic(TestSlotMHCombinators.class, "throwingTarget",
                MethodType.methodType(String.class, String.class));
            MethodHandle mh_catch = LOOKUP.findStatic(TestSlotMHCombinators.class, "catchCleanup",
                MethodType.methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle tf = MethodHandles.tryFinally(mh_throw, mh_catch);
            String r = (String) tf.invoke("test");
            // tryFinally re-throws after cleanup, unless cleanup returns non-void
            // Actually tryFinally always propagates — cleanup gets (exception, result, args)
            // but result is null when exception thrown. Still, exception propagates.
            return -1; // should not reach here
        } catch (RuntimeException e) {
            return "boom".equals(e.getMessage()) ? 1 : -2;
        } catch (Throwable t) { return -99; }
    }

    // ===== ConstantAndIdentity (from ConstantIdentityMHTest.java) =====

    public static int testConstant() {
        try {
            MethodHandle mh = MethodHandles.constant(int.class, 42);
            int r = (int) mh.invoke();
            return r == 42 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    public static int testIdentity() {
        try {
            MethodHandle mh = MethodHandles.identity(int.class);
            int r = (int) mh.invoke(7);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    public static int testIdentityString() {
        try {
            MethodHandle mh = MethodHandles.identity(String.class);
            String r = (String) mh.invoke("hello");
            return "hello".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    public static int testZero() {
        try {
            MethodHandle mh = MethodHandles.zero(int.class);
            int r = (int) mh.invoke();
            return r == 0 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    public static int testEmpty() {
        try {
            MethodHandle cat = LOOKUP.findVirtual(String.class, "concat",
                MethodType.methodType(String.class, String.class));
            MethodHandle mhEmpty = MethodHandles.empty(cat.type());
            String r = (String) mhEmpty.invoke("x", "y");
            return r == null ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== CountedLoop (from CountedLoopIterationCountsTest.java) =====

    static int step(int stepCount, int counter) { return stepCount + 1; }

    public static int testCountedLoop() {
        try {
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators.class, "step",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_m1 = MethodHandles.constant(int.class, -1);
            // countedLoop from 0 (default) to 5, init=-1, step increments
            MethodHandle loop = MethodHandles.countedLoop(
                MethodHandles.constant(int.class, 0),
                MethodHandles.constant(int.class, 5),
                mh_m1,
                mh_step);
            int r = (int) loop.invoke();
            // 5 iterations: -1 -> 0 -> 1 -> 2 -> 3 -> 4
            return r == 4 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // Counted loop with start > end should do 0 iterations
    public static int testCountedLoopZeroIter() {
        try {
            MethodHandle mh_step = LOOKUP.findStatic(TestSlotMHCombinators.class, "step",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_m1 = MethodHandles.constant(int.class, -1);
            MethodHandle loop = MethodHandles.countedLoop(
                MethodHandles.constant(int.class, 10),
                MethodHandles.constant(int.class, 5),
                mh_m1,
                mh_step);
            int r = (int) loop.invoke();
            // start > end: 0 iterations, result = init = -1
            return r == -1 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== Loop factorial (from LoopCombinatorTest.java) =====

    static int fac_zero(int k) { return 0; }
    static int fac_one(int k) { return 1; }
    static boolean fac_pred(int i, int acc, int k) { return i < k; }
    static int fac_inc(int i, int acc, int k) { return i + 1; }
    static int fac_mult(int i, int acc, int k) { return i * acc; }
    static int fac_fin(int i, int acc, int k) { return acc; }

    public static int testLoopFactorial() {
        try {
            MethodHandle mh_zero = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_zero",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_one = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_one",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_pred = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_pred",
                MethodType.methodType(boolean.class, int.class, int.class, int.class));
            MethodHandle mh_inc = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_inc",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            MethodHandle mh_mult = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_mult",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            MethodHandle mh_fin = LOOKUP.findStatic(TestSlotMHCombinators.class, "fac_fin",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            MethodHandle[] counterClause = new MethodHandle[]{mh_zero, mh_inc};
            MethodHandle[] accumulatorClause = new MethodHandle[]{mh_one, mh_mult, mh_pred, mh_fin};
            MethodHandle loop = MethodHandles.loop(counterClause, accumulatorClause);
            int result = (int) loop.invoke(5);
            return result == 120 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== GuardWithTest (basic) =====

    static boolean isPositive(int x) { return x > 0; }
    static int negate(int x) { return -x; }
    static int identity_int(int x) { return x; }

    public static int testGuardWithTest() {
        try {
            MethodHandle mh_guard = LOOKUP.findStatic(TestSlotMHCombinators.class, "isPositive",
                MethodType.methodType(boolean.class, int.class));
            MethodHandle mh_target = LOOKUP.findStatic(TestSlotMHCombinators.class, "identity_int",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_fallback = LOOKUP.findStatic(TestSlotMHCombinators.class, "negate",
                MethodType.methodType(int.class, int.class));
            MethodHandle gwt = MethodHandles.guardWithTest(mh_guard, mh_target, mh_fallback);
            int r1 = (int) gwt.invoke(5);
            int r2 = (int) gwt.invoke(-3);
            if (r1 != 5) return -1;
            if (r2 != 3) return -2;
            return 1;
        } catch (Throwable t) { return -99; }
    }

    // ===== CatchException =====

    static int thrower(int x) throws Exception {
        if (x < 0) throw new IllegalArgumentException("neg:" + x);
        return x * 2;
    }
    static int catcher(IllegalArgumentException e, int x) { return -1; }

    public static int testCatchException() {
        try {
            MethodHandle mh_thrower = LOOKUP.findStatic(TestSlotMHCombinators.class, "thrower",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_catcher = LOOKUP.findStatic(TestSlotMHCombinators.class, "catcher",
                MethodType.methodType(int.class, IllegalArgumentException.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(mh_thrower, IllegalArgumentException.class, mh_catcher);
            int r1 = (int) guarded.invoke(5);
            int r2 = (int) guarded.invoke(-3);
            if (r1 != 10) return -1;
            if (r2 != -1) return -2;
            return 1;
        } catch (Throwable t) { return -99; }
    }

    // ===== InsertArguments =====

    static int multiply(int a, int b) { return a * b; }

    public static int testInsertArguments() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "multiply",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle doubled = MethodHandles.insertArguments(mh, 1, 2);
            int r = (int) doubled.invoke(7);
            return r == 14 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // insertArguments at position 0
    public static int testInsertArgumentsPos0() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "multiply",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle times10 = MethodHandles.insertArguments(mh, 0, 10);
            int r = (int) times10.invoke(3);
            return r == 30 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== CollectArguments =====

    static int sum2(int a, int b) { return a + b; }
    static String intToStr(int x) { return Integer.toString(x); }

    public static int testCollectArguments() {
        try {
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_str = LOOKUP.findStatic(TestSlotMHCombinators.class, "intToStr",
                MethodType.methodType(String.class, int.class));
            // collectArguments(intToStr, 0, sum2) => (int,int)->String
            // calls sum2(a,b), then intToStr(result)
            MethodHandle composed = MethodHandles.collectArguments(mh_str, 0, mh_sum);
            String r = (String) composed.invoke(3, 4);
            return "7".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== asSpreader / asCollector (from SpreadCollectTest.java) =====

    static String spreadTarget(String a, int x, int y, int z, String b) {
        return a + x + y + z + b;
    }

    public static int testAsSpreader() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "spreadTarget",
                MethodType.methodType(String.class, String.class, int.class, int.class, int.class, String.class));
            MethodHandle spreader = mh.asSpreader(1, int[].class, 3);
            String r = (String) spreader.invoke("A", new int[]{4, 5, 6}, "B");
            return "A456B".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    static int sumArray(int[] arr) {
        int s = 0; for (int v : arr) s += v; return s;
    }

    public static int testAsCollector() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "sumArray",
                MethodType.methodType(int.class, int[].class));
            MethodHandle collector = mh.asCollector(int[].class, 3);
            int r = (int) collector.invoke(10, 20, 30);
            return r == 60 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== filterReturnValue =====

    static int doubleIt(int x) { return x * 2; }

    public static int testFilterReturnValue() {
        try {
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_double = LOOKUP.findStatic(TestSlotMHCombinators.class, "doubleIt",
                MethodType.methodType(int.class, int.class));
            MethodHandle filtered = MethodHandles.filterReturnValue(mh_sum, mh_double);
            int r = (int) filtered.invoke(3, 4);
            // sum2(3,4)=7, doubleIt(7)=14
            return r == 14 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== Chained combinators =====

    // fold + filter: complex composition
    public static int testFoldThenFilter() {
        try {
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mh_double = LOOKUP.findStatic(TestSlotMHCombinators.class, "doubleIt",
                MethodType.methodType(int.class, int.class));
            MethodHandle mh_add3 = LOOKUP.findStatic(TestSlotMHCombinators.class, "add3",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            // fold: add3 with sum2 at pos 0 -> (a,b) -> add3(sum2(a,b), a, b) = (a+b) + a + b = 2(a+b)
            MethodHandle folded = MethodHandles.foldArguments(mh_add3, 0, mh_sum);
            // filterReturn: double the result -> 4(a+b)
            MethodHandle combined = MethodHandles.filterReturnValue(folded, mh_double);
            int r = (int) combined.invoke(3, 4);
            // 4*(3+4) = 28
            return r == 28 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== invokeWithArguments with varargs =====

    public static int testInvokeWithArguments() {
        try {
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2",
                MethodType.methodType(int.class, int.class, int.class));
            Object result = mh_sum.invokeWithArguments(100, 200);
            return ((Integer) result) == 300 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== Exact invoker and generic invoker =====

    public static int testExactInvoker() {
        try {
            MethodType mt = MethodType.methodType(int.class, int.class, int.class);
            MethodHandle invoker = MethodHandles.exactInvoker(mt);
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2", mt);
            int r = (int) invoker.invoke(mh_sum, 11, 22);
            return r == 33 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== spreadInvoker =====

    public static int testSpreadInvoker() {
        try {
            MethodType mt = MethodType.methodType(int.class, int.class, int.class);
            MethodHandle invoker = MethodHandles.spreadInvoker(mt, 0);
            MethodHandle mh_sum = LOOKUP.findStatic(TestSlotMHCombinators.class, "sum2", mt);
            int r = (int) invoker.invoke(mh_sum, new Object[]{5, 6});
            return r == 11 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== bindTo =====

    public static int testBindTo() {
        try {
            MethodHandle mh = LOOKUP.findVirtual(String.class, "concat",
                MethodType.methodType(String.class, String.class));
            MethodHandle bound = mh.bindTo("Hello, ");
            String r = (String) bound.invoke("World");
            return "Hello, World".equals(r) ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // ===== asType widening/narrowing =====

    static long widen(long x) { return x + 1; }

    public static int testAsTypeWidening() {
        try {
            MethodHandle mh = LOOKUP.findStatic(TestSlotMHCombinators.class, "widen",
                MethodType.methodType(long.class, long.class));
            // asType to accept int (widening)
            MethodHandle adapted = mh.asType(MethodType.methodType(long.class, int.class));
            long r = (long) adapted.invoke(41);
            return r == 42L ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testFold0a: " + testFold0a());
        System.out.println("testFold1a: " + testFold1a());
        System.out.println("testFilterArgs: " + testFilterArgs());
        System.out.println("testFilterArgsPos1: " + testFilterArgsPos1());
        System.out.println("testDropArgs: " + testDropArgs());
        System.out.println("testDropArgsToMatch: " + testDropArgsToMatch());
        System.out.println("testPermuteArgs: " + testPermuteArgs());
        System.out.println("testPermuteDuplicate: " + testPermuteDuplicate());
        System.out.println("testTryFinally: " + testTryFinally());
        System.out.println("testTryFinallyWithException: " + testTryFinallyWithException());
        System.out.println("testConstant: " + testConstant());
        System.out.println("testIdentity: " + testIdentity());
        System.out.println("testIdentityString: " + testIdentityString());
        System.out.println("testZero: " + testZero());
        System.out.println("testEmpty: " + testEmpty());
        System.out.println("testCountedLoop: " + testCountedLoop());
        System.out.println("testCountedLoopZeroIter: " + testCountedLoopZeroIter());
        System.out.println("testLoopFactorial: " + testLoopFactorial());
        System.out.println("testGuardWithTest: " + testGuardWithTest());
        System.out.println("testCatchException: " + testCatchException());
        System.out.println("testInsertArguments: " + testInsertArguments());
        System.out.println("testInsertArgumentsPos0: " + testInsertArgumentsPos0());
        System.out.println("testCollectArguments: " + testCollectArguments());
        System.out.println("testAsSpreader: " + testAsSpreader());
        System.out.println("testAsCollector: " + testAsCollector());
        System.out.println("testFilterReturnValue: " + testFilterReturnValue());
        System.out.println("testFoldThenFilter: " + testFoldThenFilter());
        System.out.println("testInvokeWithArguments: " + testInvokeWithArguments());
        System.out.println("testExactInvoker: " + testExactInvoker());
        System.out.println("testSpreadInvoker: " + testSpreadInvoker());
        System.out.println("testBindTo: " + testBindTo());
        System.out.println("testAsTypeWidening: " + testAsTypeWidening());
    }
}
