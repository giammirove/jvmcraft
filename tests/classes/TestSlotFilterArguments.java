import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/FilterArgumentsTest.java
 * Tests MethodHandles.filterArguments — applies transformations to individual args.
 */
public class TestSlotFilterArguments {

    static int doubleIt(int x) { return x * 2; }
    static String prefix(String s) { return "(" + s + ")"; }
    static int add(int a, int b) { return a + b; }
    static String concat3(String a, String b, String c) { return a + b + c; }

    // filterArguments: transform one argument
    public static int testFilterSingleArg() {
        try {
            MethodHandle add = lookup().findStatic(TestSlotFilterArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle dbl = lookup().findStatic(TestSlotFilterArguments.class, "doubleIt",
                methodType(int.class, int.class));
            // Filter position 0: double the first arg before passing to add
            MethodHandle filtered = MethodHandles.filterArguments(add, 0, dbl);
            int r = (int) filtered.invokeExact(3, 4); // (3*2) + 4 = 10
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFilterSingleArg: " + t); return -99; }
    }

    // filterArguments: transform two arguments
    public static int testFilterTwoArgs() {
        try {
            MethodHandle add = lookup().findStatic(TestSlotFilterArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle dbl = lookup().findStatic(TestSlotFilterArguments.class, "doubleIt",
                methodType(int.class, int.class));
            // Filter both positions: double both args
            MethodHandle filtered = MethodHandles.filterArguments(add, 0, dbl, dbl);
            int r = (int) filtered.invokeExact(3, 5); // (3*2) + (5*2) = 16
            return r == 16 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFilterTwoArgs: " + t); return -99; }
    }

    // filterArguments at position > 0
    public static int testFilterAtPosition1() {
        try {
            MethodHandle add = lookup().findStatic(TestSlotFilterArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle dbl = lookup().findStatic(TestSlotFilterArguments.class, "doubleIt",
                methodType(int.class, int.class));
            // Filter only position 1: double the second arg
            MethodHandle filtered = MethodHandles.filterArguments(add, 1, dbl);
            int r = (int) filtered.invokeExact(3, 5); // 3 + (5*2) = 13
            return r == 13 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFilterAtPosition1: " + t); return -99; }
    }

    // filterArguments with String types
    public static int testFilterStrings() {
        try {
            MethodHandle concat = lookup().findStatic(TestSlotFilterArguments.class, "concat3",
                methodType(String.class, String.class, String.class, String.class));
            MethodHandle pfx = lookup().findStatic(TestSlotFilterArguments.class, "prefix",
                methodType(String.class, String.class));
            // Filter position 1 only
            MethodHandle filtered = MethodHandles.filterArguments(concat, 1, pfx);
            String r = (String) filtered.invokeExact("A", "B", "C");
            return "A(B)C".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFilterStrings: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testFilterSingleArg: " + testFilterSingleArg());
        System.out.println("testFilterTwoArgs: " + testFilterTwoArgs());
        System.out.println("testFilterAtPosition1: " + testFilterAtPosition1());
        System.out.println("testFilterStrings: " + testFilterStrings());
    }
}
