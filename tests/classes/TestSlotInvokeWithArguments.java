import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/InvokeWithArgumentsTest.java
 * Tests MethodHandle.invokeWithArguments — dynamic invocation with Object[].
 */
public class TestSlotInvokeWithArguments {

    static int add3(int a, int b, int c) { return a + b + c; }
    static String concat(String a, String b) { return a + b; }
    static long longAdd(long a, long b) { return a + b; }

    // Basic invokeWithArguments with ints
    public static int testInvokeWithArgs() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInvokeWithArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            Object result = mh.invokeWithArguments(10, 20, 30);
            return ((Integer) result) == 60 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInvokeWithArgs: " + t); return -99; }
    }

    // invokeWithArguments with reference types
    public static int testInvokeWithArgsStrings() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInvokeWithArguments.class, "concat",
                methodType(String.class, String.class, String.class));
            Object result = mh.invokeWithArguments("Hello", "World");
            return "HelloWorld".equals(result) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInvokeWithArgsStrings: " + t); return -99; }
    }

    // invokeWithArguments with longs (2-slot values)
    public static int testInvokeWithArgsLong() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInvokeWithArguments.class, "longAdd",
                methodType(long.class, long.class, long.class));
            Object result = mh.invokeWithArguments(100L, 200L);
            return ((Long) result) == 300L ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInvokeWithArgsLong: " + t); return -99; }
    }

    // WrongMethodTypeException when too few arguments
    public static int testInvokeWithArgsTooFew() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInvokeWithArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            try {
                mh.invokeWithArguments(1, 2); // missing one arg
                return -1; // should not reach
            } catch (WrongMethodTypeException e) {
                return 1;
            }
        } catch (Throwable t) { System.out.println("testInvokeWithArgsTooFew: " + t); return -99; }
    }

    // invokeWithArguments on a transformed handle (filter + invoke)
    public static int testInvokeWithArgsOnTransformed() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInvokeWithArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            // Drop first arg: (String, int, int, int) -> int
            MethodHandle dropped = MethodHandles.dropArguments(mh, 0, String.class);
            Object result = dropped.invokeWithArguments("ignored", 5, 6, 7);
            return ((Integer) result) == 18 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInvokeWithArgsOnTransformed: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testInvokeWithArgs: " + testInvokeWithArgs());
        System.out.println("testInvokeWithArgsStrings: " + testInvokeWithArgsStrings());
        System.out.println("testInvokeWithArgsLong: " + testInvokeWithArgsLong());
        System.out.println("testInvokeWithArgsTooFew: " + testInvokeWithArgsTooFew());
        System.out.println("testInvokeWithArgsOnTransformed: " + testInvokeWithArgsOnTransformed());
    }
}
