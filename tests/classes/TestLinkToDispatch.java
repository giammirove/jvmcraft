import java.lang.invoke.*;

/**
 * Tests derived from OpenJDK's RicochetTest, BigArityTest, and
 * MethodHandlesInsertArgumentsTest — adapted to catch the bug where
 * raw primitive int values collide with heap object refs.
 *
 * Each test returns 0 on success, negative on error/exception, positive = failure count.
 */
public class TestLinkToDispatch {

    // ═══ 1. insertArguments: bind ints 0-199 as captured args (BoundMethodHandle) ═══
    // Exercises: DMH$Holder.invokeStatic → linkToStatic with bound primitive int
    static int addThree(int a, int b, int c) { return a + b + c; }

    public static int testInsertArgs() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle base = L.findStatic(TestLinkToDispatch.class, "addThree",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            for (int i = 0; i < 200; i++) {
                // Bind first arg to i
                MethodHandle bound = MethodHandles.insertArguments(base, 0, i);
                int r = (int) bound.invokeExact(1, 2);
                if (r != i + 3) failures++;

                // Bind second arg to i
                MethodHandle bound2 = MethodHandles.insertArguments(base, 1, i);
                int r2 = (int) bound2.invokeExact(1, 2);
                if (r2 != 1 + i + 2) failures++;

                // Bind third arg to i
                MethodHandle bound3 = MethodHandles.insertArguments(base, 2, i);
                int r3 = (int) bound3.invokeExact(1, 2);
                if (r3 != 1 + 2 + i) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 2. filterReturnValue: chain int→int through filter ═══
    // Exercises: DelegatingMethodHandle$Holder → linkToStatic with int return value
    static int doubleIt(int x) { return x * 2; }
    static int addOne(int x) { return x + 1; }

    public static int testFilterReturn() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle dbl = L.findStatic(TestLinkToDispatch.class, "doubleIt",
                MethodType.methodType(int.class, int.class));
            MethodHandle inc = L.findStatic(TestLinkToDispatch.class, "addOne",
                MethodType.methodType(int.class, int.class));
            MethodHandle chain = MethodHandles.filterReturnValue(dbl, inc);
            for (int i = 0; i < 200; i++) {
                int r = (int) chain.invokeExact(i);
                if (r != i * 2 + 1) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 3. filterArguments: transform int arg before dispatch ═══
    // Exercises: argument adaptation in LambdaForm with primitive int
    static int identity(int x) { return x; }

    public static int testFilterArgs() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle target = L.findStatic(TestLinkToDispatch.class, "addThree",
                MethodType.methodType(int.class, int.class, int.class, int.class));
            MethodHandle inc = L.findStatic(TestLinkToDispatch.class, "addOne",
                MethodType.methodType(int.class, int.class));
            // Filter arg 0: addOne applied before target sees it
            MethodHandle filtered = MethodHandles.filterArguments(target, 0, inc);
            for (int i = 0; i < 200; i++) {
                int r = (int) filtered.invokeExact(i, 10, 20);
                if (r != (i + 1) + 10 + 20) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 4. permuteArguments: reorder int args ═══
    // Exercises: argument shuffling in LambdaForm
    static int sub(int a, int b) { return a - b; }

    public static int testPermute() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle target = L.findStatic(TestLinkToDispatch.class, "sub",
                MethodType.methodType(int.class, int.class, int.class));
            // Swap arguments: permute(target, type, 1, 0) means target(b, a)
            MethodHandle swapped = MethodHandles.permuteArguments(target,
                MethodType.methodType(int.class, int.class, int.class), 1, 0);
            for (int i = 0; i < 200; i++) {
                int r = (int) swapped.invokeExact(i, 100);
                // swapped(i, 100) = target(100, i) = 100 - i
                if (r != 100 - i) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 5. guardWithTest: conditional dispatch with int args ═══
    // Exercises: branching in LambdaForm with primitive int predicates
    static boolean isPositive(int x) { return x > 0; }
    static int negate(int x) { return -x; }

    public static int testGuardWithTest() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle test = L.findStatic(TestLinkToDispatch.class, "isPositive",
                MethodType.methodType(boolean.class, int.class));
            MethodHandle target = L.findStatic(TestLinkToDispatch.class, "identity",
                MethodType.methodType(int.class, int.class));
            MethodHandle fallback = L.findStatic(TestLinkToDispatch.class, "negate",
                MethodType.methodType(int.class, int.class));
            MethodHandle guarded = MethodHandles.guardWithTest(test, target, fallback);
            for (int i = -100; i < 200; i++) {
                int r = (int) guarded.invokeExact(i);
                int expected = (i > 0) ? i : -i;
                if (r != expected) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 6. Multiple int args through linkToStatic (wide arity) ═══
    // Exercises: popping many int slots from stack in correct order
    static int sum5(int a, int b, int c, int d, int e) { return a + b + c + d + e; }

    public static int testWideArity() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findStatic(TestLinkToDispatch.class, "sum5",
                MethodType.methodType(int.class, int.class, int.class, int.class, int.class, int.class));
            for (int i = 0; i < 200; i++) {
                int r = (int) mh.invokeExact(i, i+1, i+2, i+3, i+4);
                if (r != 5*i + 10) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 7. Mixed long+int through linkToStatic ═══
    // Exercises: cat-2 (long) slot handling interleaved with int in linkTo dispatch
    static long mixedLongInt(long a, int b, long c, int d) { return a + b + c + d; }

    public static int testMixedLongInt() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findStatic(TestLinkToDispatch.class, "mixedLongInt",
                MethodType.methodType(long.class, long.class, int.class, long.class, int.class));
            for (int i = 0; i < 200; i++) {
                long r = (long) mh.invokeExact((long)i, i, (long)(i*2), i*3);
                if (r != (long)i + i + (long)(i*2) + i*3) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 8. Virtual dispatch with int return + int arg (linkToVirtual) ═══
    static abstract class Shape {
        abstract int area(int scale);
    }
    static class Square extends Shape {
        int side;
        Square(int s) { this.side = s; }
        int area(int scale) { return side * side * scale; }
    }
    static class Rect extends Shape {
        int w, h;
        Rect(int w, int h) { this.w = w; this.h = h; }
        int area(int scale) { return w * h * scale; }
    }

    public static int testVirtualDispatch() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findVirtual(Shape.class, "area",
                MethodType.methodType(int.class, int.class));
            for (int i = 1; i < 100; i++) {
                Shape sq = new Square(i);
                Shape rc = new Rect(i, i + 1);
                int r1 = (int) mh.invoke(sq, i);
                if (r1 != i * i * i) failures++;
                int r2 = (int) mh.invoke(rc, i);
                if (r2 != i * (i + 1) * i) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // ═══ 9. Repeated concat with different patterns (original bug scenario extended) ═══
    public static int testConcatVariety() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            String s1 = "a" + i;
            String s2 = i + "b";
            String s3 = "c" + i + "d";
            String istr = String.valueOf(i);
            if (!s1.equals("a" + istr)) failures++;
            if (!s2.equals(istr + "b")) failures++;
            if (!s3.equals("c" + istr + "d")) failures++;
        }
        return failures;
    }

    // ═══ 10. asType conversion: int passed where Object expected, then back ═══
    // Exercises: type adaptation in LambdaForm (int → Object → int)
    static Object boxAndReturn(Object x) { return x; }

    public static int testAsTypeConvert() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle box = L.findStatic(TestLinkToDispatch.class, "boxAndReturn",
                MethodType.methodType(Object.class, Object.class));
            // Adapt: (int)int via asType wrapping
            MethodHandle adapted = box.asType(MethodType.methodType(int.class, int.class));
            for (int i = 0; i < 200; i++) {
                int r = (int) adapted.invokeExact(i);
                if (r != i) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }
}
