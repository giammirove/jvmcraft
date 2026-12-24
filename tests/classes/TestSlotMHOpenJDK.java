import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * Ported from openjdk-src/test/jdk/java/lang/invoke/
 * Tests: CallSiteTest, FoldTest, DropArgumentsTest, InvokeWithArgumentsTest
 */
public class TestSlotMHOpenJDK {

    // === From CallSiteTest.java ===
    // MutableCallSite: setTarget then invoke
    public static int testMutableCallSite() {
        try {
            MethodHandle mh_foo = lookup().findStatic(TestSlotMHOpenJDK.class, "foo", methodType(int.class, int.class, int.class));
            MethodHandle mh_bar = lookup().findStatic(TestSlotMHOpenJDK.class, "bar", methodType(int.class, int.class, int.class));
            MutableCallSite mcs = new MutableCallSite(mh_foo);
            MethodHandle invoker = mcs.dynamicInvoker();

            mcs.setTarget(mh_foo);
            int r1 = (int) invoker.invokeExact(3, 7);
            if (r1 != 10) return -1; // foo = add

            mcs.setTarget(mh_bar);
            int r2 = (int) invoker.invokeExact(3, 7);
            if (r2 != 21) return -2; // bar = multiply

            mcs.setTarget(mh_foo);
            int r3 = (int) invoker.invokeExact(5, 5);
            if (r3 != 10) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testMutableCallSite: " + t);
            return -99;
        }
    }

    // === From FoldTest.java: testFold0a ===
    // foldArguments: fold first args with a combiner
    public static int testFoldArguments() {
        try {
            MethodHandle adder = lookup().findStatic(TestSlotMHOpenJDK.class, "adder3",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle multer = lookup().findStatic(TestSlotMHOpenJDK.class, "multer",
                methodType(int.class, int.class, int.class, int.class, int.class));

            // fold: multer(adder(a,b,c), a, b, c)
            MethodHandle fold = MethodHandles.foldArguments(multer, adder);
            // fold.type() = (int,int,int)int — adder consumes all 3, result prepended to multer
            int r = (int) fold.invoke(3, 4, 5);
            // adder(3,4,5)=12, multer(12,3,4,5)=12*3*4*5=720
            if (r != 720) return -1;

            return 1;
        } catch (Throwable t) {
            System.out.println("testFoldArguments: " + t);
            return -99;
        }
    }

    // === From DropArgumentsTest.java ===
    // dropArguments: ignore some positions
    public static int testDropArguments() {
        try {
            MethodHandle cat = lookup().findVirtual(String.class, "concat", methodType(String.class, String.class));
            // cat: (String, String) -> String

            // Drop args at position 0 (insert 2 ignored args before receiver)
            MethodHandle d = MethodHandles.dropArguments(cat, 0, int.class, double.class);
            // d: (int, double, String, String) -> String
            String r = (String) d.invoke(42, 3.14, "hello", " world");
            if (!"hello world".equals(r)) return -1;

            return 1;
        } catch (Throwable t) {
            System.out.println("testDropArguments: " + t);
            return -99;
        }
    }

    // === From InvokeWithArgumentsTest.java ===
    // invokeWithArguments: varargs-style invocation
    public static int testInvokeWithArguments() {
        try {
            MethodHandle add = lookup().findStatic(TestSlotMHOpenJDK.class, "foo",
                methodType(int.class, int.class, int.class));

            Object result = add.invokeWithArguments(10, 20);
            if (!Integer.valueOf(30).equals(result)) return -1;

            result = add.invokeWithArguments(java.util.List.of(7, 8));
            if (!Integer.valueOf(15).equals(result)) return -2;

            return 1;
        } catch (Throwable t) {
            System.out.println("testInvokeWithArguments: " + t);
            return -99;
        }
    }

    // === From PermuteArgsTest (simplified) ===
    // permuteArguments: reorder parameters
    public static int testPermuteArguments() {
        try {
            MethodHandle sub = lookup().findStatic(TestSlotMHOpenJDK.class, "subtract",
                methodType(int.class, int.class, int.class));

            // swap args: sub(b, a) instead of sub(a, b)
            MethodHandle swapped = MethodHandles.permuteArguments(sub,
                methodType(int.class, int.class, int.class), 1, 0);

            int r1 = (int) sub.invokeExact(10, 3); // 10-3=7
            if (r1 != 7) return -1;

            int r2 = (int) swapped.invokeExact(10, 3); // sub(3,10) = 3-10 = -7
            if (r2 != -7) return -2;

            // duplicate arg: sub(a, a) = 0
            MethodHandle dup = MethodHandles.permuteArguments(sub,
                methodType(int.class, int.class), 0, 0);
            int r3 = (int) dup.invokeExact(42);
            if (r3 != 0) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testPermuteArguments: " + t);
            return -99;
        }
    }

    // === From FilterArgumentsTest (simplified) ===
    // filterArguments: transform individual args before target
    public static int testFilterArguments() {
        try {
            MethodHandle add = lookup().findStatic(TestSlotMHOpenJDK.class, "foo",
                methodType(int.class, int.class, int.class));
            MethodHandle doubler = lookup().findStatic(TestSlotMHOpenJDK.class, "doubleIt",
                methodType(int.class, int.class));

            // filter first arg: add(double(a), b) = 2a + b
            MethodHandle filtered = MethodHandles.filterArguments(add, 0, doubler);
            int r = (int) filtered.invokeExact(3, 5); // 2*3 + 5 = 11
            if (r != 11) return -1;

            // filter both args: add(double(a), double(b)) = 2a + 2b
            MethodHandle both = MethodHandles.filterArguments(add, 0, doubler, doubler);
            int r2 = (int) both.invokeExact(3, 5); // 6 + 10 = 16
            if (r2 != 16) return -2;

            return 1;
        } catch (Throwable t) {
            System.out.println("testFilterArguments: " + t);
            return -99;
        }
    }

    // === From guardWithTest pattern ===
    // guardWithTest: conditional dispatch
    public static int testGuardWithTest() {
        try {
            MethodHandle isPositive = lookup().findStatic(TestSlotMHOpenJDK.class, "isPositive",
                methodType(boolean.class, int.class));
            MethodHandle negate = lookup().findStatic(TestSlotMHOpenJDK.class, "negate",
                methodType(int.class, int.class));
            MethodHandle identity = MethodHandles.identity(int.class);

            // if (isPositive(x)) return identity(x) else return negate(x)
            // i.e., abs(x)
            MethodHandle abs = MethodHandles.guardWithTest(isPositive, identity, negate);
            int r1 = (int) abs.invokeExact(5);
            if (r1 != 5) return -1;
            int r2 = (int) abs.invokeExact(-3);
            if (r2 != 3) return -2;
            int r3 = (int) abs.invokeExact(0);
            if (r3 != 0) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testGuardWithTest: " + t);
            return -99;
        }
    }

    // === From catchException tests ===
    // catchException: handle exceptions in MH chain
    public static int testCatchException() {
        try {
            MethodHandle thrower = lookup().findStatic(TestSlotMHOpenJDK.class, "parseInt",
                methodType(int.class, String.class));
            MethodHandle catcher = lookup().findStatic(TestSlotMHOpenJDK.class, "onNumberFormat",
                methodType(int.class, NumberFormatException.class, String.class));

            MethodHandle safe = MethodHandles.catchException(thrower, NumberFormatException.class, catcher);
            int r1 = (int) safe.invokeExact("42");
            if (r1 != 42) return -1;

            int r2 = (int) safe.invokeExact("notAnInt");
            if (r2 != -1) return -2;

            int r3 = (int) safe.invokeExact("100");
            if (r3 != 100) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testCatchException: " + t);
            return -99;
        }
    }

    // Helper methods
    static int foo(int a, int b) { return a + b; }
    static int bar(int a, int b) { return a * b; }
    static int subtract(int a, int b) { return a - b; }
    static int doubleIt(int x) { return x * 2; }
    static int negate(int x) { return -x; }
    static boolean isPositive(int x) { return x >= 0; }
    static int adder3(int a, int b, int c) { return a + b + c; }
    static int multer(int a, int b, int c, int d) { return a * b * c * d; }
    static int parseInt(String s) { return Integer.parseInt(s); }
    static int onNumberFormat(NumberFormatException e, String s) { return -1; }

    public static void main(String[] args) {
        System.out.println("mutableCallSite: " + testMutableCallSite());
        System.out.println("foldArguments: " + testFoldArguments());
        System.out.println("dropArguments: " + testDropArguments());
        System.out.println("invokeWithArguments: " + testInvokeWithArguments());
        System.out.println("permuteArguments: " + testPermuteArguments());
        System.out.println("filterArguments: " + testFilterArguments());
        System.out.println("guardWithTest: " + testGuardWithTest());
        System.out.println("catchException: " + testCatchException());
    }
}
