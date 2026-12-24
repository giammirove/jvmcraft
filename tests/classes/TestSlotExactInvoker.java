import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/MethodHandlesInvokersTest.java
 * Tests exactInvoker/invoker — meta-calling: invoking a MH through another MH.
 */
public class TestSlotExactInvoker {

    static int add(int a, int b) { return a + b; }
    static int mul(int a, int b) { return a * b; }
    static String greet(String name) { return "Hi " + name; }

    // exactInvoker: type-exact invocation
    public static int testExactInvoker() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle inv = MethodHandles.exactInvoker(mt);
            MethodHandle add = lookup().findStatic(TestSlotExactInvoker.class, "add", mt);
            // inv.type is (MethodHandle, int, int) -> int
            int r = (int) inv.invokeExact(add, 5, 6);
            return r == 11 ? 1 : -1;
        } catch (Throwable t) { System.out.println("exactInvoker: " + t); return -99; }
    }

    // Switch target: same invoker, different MH
    public static int testExactInvokerSwitch() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle inv = MethodHandles.exactInvoker(mt);
            MethodHandle add = lookup().findStatic(TestSlotExactInvoker.class, "add", mt);
            MethodHandle mul = lookup().findStatic(TestSlotExactInvoker.class, "mul", mt);
            int r1 = (int) inv.invokeExact(add, 3, 4);
            int r2 = (int) inv.invokeExact(mul, 3, 4);
            return (r1 == 7 && r2 == 12) ? 1 : -1;
        } catch (Throwable t) { System.out.println("exactInvokerSwitch: " + t); return -99; }
    }

    // invoker (generic): allows type adaptation
    public static int testInvoker() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle inv = MethodHandles.invoker(mt);
            MethodHandle add = lookup().findStatic(TestSlotExactInvoker.class, "add", mt);
            int r = (int) inv.invoke(add, 5, 6);
            return r == 11 ? 1 : -1;
        } catch (Throwable t) { System.out.println("invoker: " + t); return -99; }
    }

    // MutableCallSite with dynamicInvoker — runtime target switching
    public static int testDynamicInvoker() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle add = lookup().findStatic(TestSlotExactInvoker.class, "add", mt);
            MethodHandle mul = lookup().findStatic(TestSlotExactInvoker.class, "mul", mt);

            MutableCallSite mcs = new MutableCallSite(mt);
            mcs.setTarget(add);
            MethodHandle invoker = mcs.dynamicInvoker();

            int r1 = (int) invoker.invokeExact(3, 4);
            if (r1 != 7) return -1;

            mcs.setTarget(mul);
            int r2 = (int) invoker.invokeExact(3, 4);
            if (r2 != 12) return -2;

            return 1;
        } catch (Throwable t) { System.out.println("dynamicInvoker: " + t); return -99; }
    }

    // VolatileCallSite — like MutableCallSite but volatile semantics
    public static int testVolatileCallSite() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle add = lookup().findStatic(TestSlotExactInvoker.class, "add", mt);

            VolatileCallSite vcs = new VolatileCallSite(mt);
            vcs.setTarget(add);
            MethodHandle invoker = vcs.dynamicInvoker();

            int r = (int) invoker.invokeExact(10, 20);
            return r == 30 ? 1 : -1;
        } catch (Throwable t) { System.out.println("volatileCallSite: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("exactInvoker: " + testExactInvoker());
        System.out.println("exactInvokerSwitch: " + testExactInvokerSwitch());
        System.out.println("invoker: " + testInvoker());
        System.out.println("dynamicInvoker: " + testDynamicInvoker());
        System.out.println("volatileCallSite: " + testVolatileCallSite());
    }
}
