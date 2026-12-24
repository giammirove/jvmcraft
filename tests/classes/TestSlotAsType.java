import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * Tests MethodHandle.asType and explicitCastArguments — type adaptation/widening/boxing.
 */
public class TestSlotAsType {

    static int identity(int x) { return x; }
    static long widen(long x) { return x; }
    static String objToString(Object o) { return String.valueOf(o); }
    static int unbox(Integer i) { return i; }
    static Object box(int x) { return Integer.valueOf(x); }

    // Widening: int → long adaptation
    public static int testWideningInt() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "widen",
                methodType(long.class, long.class));
            // Adapt to accept int instead of long (widening)
            MethodHandle adapted = mh.asType(methodType(long.class, int.class));
            long r = (long) adapted.invokeExact(42);
            return r == 42L ? 1 : -1;
        } catch (Throwable t) { System.out.println("testWideningInt: " + t); return -99; }
    }

    // Boxing: int → Integer adaptation
    public static int testBoxing() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "unbox",
                methodType(int.class, Integer.class));
            // Adapt to accept int (will auto-box to Integer)
            MethodHandle adapted = mh.asType(methodType(int.class, int.class));
            int r = (int) adapted.invokeExact(7);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testBoxing: " + t); return -99; }
    }

    // Unboxing: Integer → int adaptation
    public static int testUnboxing() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "identity",
                methodType(int.class, int.class));
            // Adapt to accept Integer (will auto-unbox)
            MethodHandle adapted = mh.asType(methodType(int.class, Integer.class));
            int r = (int) adapted.invokeExact(Integer.valueOf(99));
            return r == 99 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testUnboxing: " + t); return -99; }
    }

    // Reference widening: String → Object
    public static int testRefWidening() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "objToString",
                methodType(String.class, Object.class));
            // Adapt to accept String (widening String→Object)
            MethodHandle adapted = mh.asType(methodType(String.class, String.class));
            String r = (String) adapted.invokeExact("hello");
            return "hello".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testRefWidening: " + t); return -99; }
    }

    // Return type adaptation: int → Object (boxing return)
    public static int testReturnBoxing() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "identity",
                methodType(int.class, int.class));
            MethodHandle adapted = mh.asType(methodType(Object.class, int.class));
            Object r = adapted.invokeExact(55);
            return (r instanceof Integer && (Integer)r == 55) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testReturnBoxing: " + t); return -99; }
    }

    // explicitCastArguments: narrowing cast long → int
    public static int testExplicitCastNarrowing() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotAsType.class, "identity",
                methodType(int.class, int.class));
            MethodHandle adapted = MethodHandles.explicitCastArguments(mh,
                methodType(int.class, long.class));
            int r = (int) adapted.invokeExact(123L);
            return r == 123 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testExplicitCastNarrowing: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testWideningInt: " + testWideningInt());
        System.out.println("testBoxing: " + testBoxing());
        System.out.println("testUnboxing: " + testUnboxing());
        System.out.println("testRefWidening: " + testRefWidening());
        System.out.println("testReturnBoxing: " + testReturnBoxing());
        System.out.println("testExplicitCastNarrowing: " + testExplicitCastNarrowing());
    }
}
