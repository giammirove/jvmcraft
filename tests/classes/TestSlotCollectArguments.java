import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/MethodHandlesCollectArgsTest.java
 * Tests MethodHandles.collectArguments — applies a filter to a range and inserts result.
 */
public class TestSlotCollectArguments {

    static int add(int a, int b) { return a + b; }
    static int mul(int x, int y) { return x * y; }
    static String strcat(String a, String b) { return a + b; }
    static int strlen(String s) { return s.length(); }

    // collectArguments: collect two ints at pos 0, feed to add, result goes to mul
    // target = mul(int, int); filter = add(int, int)
    // collectArguments(mul, 0, add): (a, b, c) → mul(add(a, b), c)
    public static int testCollectBasic() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCollectArguments.class, "mul",
                methodType(int.class, int.class, int.class));
            MethodHandle filter = lookup().findStatic(TestSlotCollectArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle collected = MethodHandles.collectArguments(target, 0, filter);
            // (3, 4, 5) → mul(add(3, 4), 5) = mul(7, 5) = 35
            int r = (int) collected.invoke(3, 4, 5);
            return r == 35 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCollectBasic: " + t); return -99; }
    }

    // collectArguments at position 1
    // target = mul(int, int); filter = add(int, int)
    // collectArguments(mul, 1, add): (a, b, c) → mul(a, add(b, c))
    public static int testCollectAtPos1() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCollectArguments.class, "mul",
                methodType(int.class, int.class, int.class));
            MethodHandle filter = lookup().findStatic(TestSlotCollectArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle collected = MethodHandles.collectArguments(target, 1, filter);
            // (2, 3, 7) → mul(2, add(3, 7)) = mul(2, 10) = 20
            int r = (int) collected.invoke(2, 3, 7);
            return r == 20 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCollectAtPos1: " + t); return -99; }
    }

    // collectArguments with mixed types: collect String→int, feed to int target
    public static int testCollectMixedTypes() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCollectArguments.class, "add",
                methodType(int.class, int.class, int.class));
            MethodHandle filter = lookup().findStatic(TestSlotCollectArguments.class, "strlen",
                methodType(int.class, String.class));
            // collectArguments(add, 0, strlen): (String, int) → add(strlen(s), i)
            MethodHandle collected = MethodHandles.collectArguments(target, 0, filter);
            int r = (int) collected.invoke("hello", 3); // add(5, 3) = 8
            return r == 8 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCollectMixedTypes: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testCollectBasic: " + testCollectBasic());
        System.out.println("testCollectAtPos1: " + testCollectAtPos1());
        System.out.println("testCollectMixedTypes: " + testCollectMixedTypes());
    }
}
