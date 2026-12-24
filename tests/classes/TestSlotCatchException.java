import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/MethodHandles/CatchExceptionTest.java
 * Tests MethodHandles.catchException — exception path dispatch.
 */
public class TestSlotCatchException {

    static int normalPath(int x) { return x * 2; }

    static int thrower(int x) {
        if (x < 0) throw new IllegalArgumentException("negative: " + x);
        return x * 2;
    }

    static int handler(IllegalArgumentException e, int x) {
        return -1;
    }

    // Basic: target never throws => returns target result
    public static int testCatchNoThrow() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCatchException.class, "normalPath",
                methodType(int.class, int.class));
            MethodHandle handler = lookup().findStatic(TestSlotCatchException.class, "handler",
                methodType(int.class, IllegalArgumentException.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(target, IllegalArgumentException.class, handler);
            int r = (int) guarded.invokeExact(5);
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { return -99; }
    }

    // Target throws => handler invoked with exception + original args
    public static int testCatchThrows() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCatchException.class, "thrower",
                methodType(int.class, int.class));
            MethodHandle handler = lookup().findStatic(TestSlotCatchException.class, "handler",
                methodType(int.class, IllegalArgumentException.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(target, IllegalArgumentException.class, handler);
            int r = (int) guarded.invokeExact(-5);
            return r == -1 ? 1 : -2;
        } catch (Throwable t) { return -99; }
    }

    // Different exception type => NOT caught, propagates
    static int throwerNPE(int x) { throw new NullPointerException("npe"); }

    public static int testCatchWrongType() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCatchException.class, "throwerNPE",
                methodType(int.class, int.class));
            MethodHandle handler = lookup().findStatic(TestSlotCatchException.class, "handler",
                methodType(int.class, IllegalArgumentException.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(target, IllegalArgumentException.class, handler);
            try {
                int r = (int) guarded.invokeExact(1);
                return -1; // should not reach here
            } catch (NullPointerException e) {
                return 1; // correct: NPE propagated
            }
        } catch (Throwable t) { return -99; }
    }

    // Multi-arg: handler gets exception + all trailing args
    static int add3(int a, int b, int c) {
        if (a < 0) throw new IllegalArgumentException("neg");
        return a + b + c;
    }

    static int handler3(IllegalArgumentException e, int a, int b, int c) {
        return -(b + c);
    }

    public static int testCatchMultiArg() {
        try {
            MethodHandle target = lookup().findStatic(TestSlotCatchException.class, "add3",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle handler = lookup().findStatic(TestSlotCatchException.class, "handler3",
                methodType(int.class, IllegalArgumentException.class, int.class, int.class, int.class));
            MethodHandle guarded = MethodHandles.catchException(target, IllegalArgumentException.class, handler);
            int r = (int) guarded.invokeExact(-1, 10, 20);
            return r == -30 ? 1 : -2;
        } catch (Throwable t) { return -99; }
    }

    public static void main(String[] args) {
        System.out.println("catchNoThrow: " + testCatchNoThrow());
        System.out.println("catchThrows: " + testCatchThrows());
        System.out.println("catchWrongType: " + testCatchWrongType());
        System.out.println("catchMultiArg: " + testCatchMultiArg());
    }
}
