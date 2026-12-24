import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * Tests MethodHandles.guardWithTest — conditional dispatch.
 */
public class TestSlotGuardWithTest {

    static boolean isPositive(int x) { return x > 0; }
    static int negate(int x) { return -x; }
    static int doubleIt(int x) { return x * 2; }
    static boolean isNull(Object o) { return o == null; }
    static String fallback(Object o) { return "null"; }
    static String show(Object o) { return o.toString(); }

    // Basic guardWithTest: if positive, double; else negate
    public static int testGuardBasic() {
        try {
            MethodHandle test = lookup().findStatic(TestSlotGuardWithTest.class, "isPositive",
                methodType(boolean.class, int.class));
            MethodHandle target = lookup().findStatic(TestSlotGuardWithTest.class, "doubleIt",
                methodType(int.class, int.class));
            MethodHandle fallback = lookup().findStatic(TestSlotGuardWithTest.class, "negate",
                methodType(int.class, int.class));
            MethodHandle guarded = MethodHandles.guardWithTest(test, target, fallback);
            int r1 = (int) guarded.invokeExact(5);   // positive → 10
            int r2 = (int) guarded.invokeExact(-3);  // negative → 3
            return (r1 == 10 && r2 == 3) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGuardBasic: " + t); return -99; }
    }

    // guardWithTest with reference types
    public static int testGuardWithNull() {
        try {
            MethodHandle test = lookup().findStatic(TestSlotGuardWithTest.class, "isNull",
                methodType(boolean.class, Object.class));
            MethodHandle target = lookup().findStatic(TestSlotGuardWithTest.class, "fallback",
                methodType(String.class, Object.class));
            MethodHandle fb = lookup().findStatic(TestSlotGuardWithTest.class, "show",
                methodType(String.class, Object.class));
            MethodHandle guarded = MethodHandles.guardWithTest(test, target, fb);
            String r1 = (String) guarded.invokeExact((Object) null);
            String r2 = (String) guarded.invokeExact((Object) "hello");
            return ("null".equals(r1) && "hello".equals(r2)) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGuardWithNull: " + t); return -99; }
    }

    // guardWithTest with constant test (always true / always false)
    public static int testGuardConstant() {
        try {
            MethodHandle target = MethodHandles.constant(int.class, 42);
            MethodHandle fallback = MethodHandles.constant(int.class, -1);
            MethodHandle alwaysTrue = MethodHandles.dropArguments(
                MethodHandles.constant(boolean.class, true), 0);
            // Both target and fallback take no args; test also takes no args
            MethodHandle guarded = MethodHandles.guardWithTest(alwaysTrue, target, fallback);
            int r = (int) guarded.invokeExact();
            return r == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGuardConstant: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testGuardBasic: " + testGuardBasic());
        System.out.println("testGuardWithNull: " + testGuardWithNull());
        System.out.println("testGuardConstant: " + testGuardConstant());
    }
}
