import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/MethodHandlesInsertArgumentsTest.java
 * Tests MethodHandles.insertArguments — binds specific values to positions.
 */
public class TestSlotInsertArguments {

    static int add3(int a, int b, int c) { return a + b + c; }
    static String format(String prefix, int value, String suffix) { return prefix + value + suffix; }

    // Insert at position 0: bind first argument
    public static int testInsertFirst() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInsertArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle bound = MethodHandles.insertArguments(mh, 0, 100);
            int r = (int) bound.invokeExact(20, 3); // 100 + 20 + 3 = 123
            return r == 123 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInsertFirst: " + t); return -99; }
    }

    // Insert at position 1: bind middle argument
    public static int testInsertMiddle() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInsertArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle bound = MethodHandles.insertArguments(mh, 1, 50);
            int r = (int) bound.invokeExact(10, 5); // 10 + 50 + 5 = 65
            return r == 65 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInsertMiddle: " + t); return -99; }
    }

    // Insert multiple arguments at once
    public static int testInsertMultiple() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInsertArguments.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle bound = MethodHandles.insertArguments(mh, 0, 1, 2, 3);
            int r = (int) bound.invokeExact(); // 1 + 2 + 3 = 6
            return r == 6 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInsertMultiple: " + t); return -99; }
    }

    // Insert with mixed types (String, int, String)
    public static int testInsertMixed() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotInsertArguments.class, "format",
                methodType(String.class, String.class, int.class, String.class));
            MethodHandle bound = MethodHandles.insertArguments(mh, 1, 42);
            String r = (String) bound.invokeExact("[", "]"); // "[" + 42 + "]"
            return "[42]".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInsertMixed: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testInsertFirst: " + testInsertFirst());
        System.out.println("testInsertMiddle: " + testInsertMiddle());
        System.out.println("testInsertMultiple: " + testInsertMultiple());
        System.out.println("testInsertMixed: " + testInsertMixed());
    }
}
