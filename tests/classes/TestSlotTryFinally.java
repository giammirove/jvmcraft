import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/TryFinallyTest.java
 * Tests MethodHandles.tryFinally — cleanup handler always runs.
 */
public class TestSlotTryFinally {

    static String greet(String name) { return "Hello " + name; }

    // cleanup signature: (Throwable, returnType, originalArgs...)
    static String exclaim(Throwable t, String result, String name) {
        return result + "!";
    }

    static String thrower(String name) {
        throw new RuntimeException("oops: " + name);
    }


    // Normal path: cleanup sees (null, result, args)
    public static int testTryFinallyNormal() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotTryFinally.class, "greet",
                methodType(String.class, String.class));
            MethodHandle cleanup = lookup().findStatic(TestSlotTryFinally.class, "exclaim",
                methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle tf = MethodHandles.tryFinally(target, cleanup);
            String r = (String) tf.invokeExact("world");
            return "Hello world!".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("tryFinallyNormal: " + t); return -99; }
    }

    // Exception path: tryFinally always re-throws, but cleanup still runs.
    // Verify cleanup ran via side effect and exception propagates.
    static String cleanupCapture = null;

    static String handleExcSideEffect(Throwable t, String result, String name) {
        cleanupCapture = "caught for " + name;
        return cleanupCapture;
    }

    public static int testTryFinallyException() {
        try {
            cleanupCapture = null;
            MethodHandle target = lookup().findStatic(TestSlotTryFinally.class, "thrower",
                methodType(String.class, String.class));
            MethodHandle cleanup = lookup().findStatic(TestSlotTryFinally.class, "handleExcSideEffect",
                methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle tf = MethodHandles.tryFinally(target, cleanup);
            try {
                String r = (String) tf.invokeExact("Bob");
                return -1; // should not reach here
            } catch (RuntimeException e) {
                // Exception should propagate, but cleanup should have run
                return "caught for Bob".equals(cleanupCapture) ? 1 : -2;
            }
        } catch (Throwable t) { System.out.println("tryFinallyException: " + t); return -99; }
    }

    // Void return type
    static int sideEffect = 0;
    static void doWork(int x) { sideEffect = x; }
    static void cleanupVoid(Throwable t, int x) { sideEffect += 100; }

    public static int testTryFinallyVoid() {
        try {
            sideEffect = 0;
            MethodHandle target = lookup().findStatic(TestSlotTryFinally.class, "doWork",
                methodType(void.class, int.class));
            MethodHandle cleanup = lookup().findStatic(TestSlotTryFinally.class, "cleanupVoid",
                methodType(void.class, Throwable.class, int.class));
            MethodHandle tf = MethodHandles.tryFinally(target, cleanup);
            tf.invokeExact(42);
            return sideEffect == 142 ? 1 : -1;
        } catch (Throwable t) { System.out.println("tryFinallyVoid: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("tryFinallyNormal: " + testTryFinallyNormal());
        System.out.println("tryFinallyException: " + testTryFinallyException());
        System.out.println("tryFinallyVoid: " + testTryFinallyVoid());
    }
}
