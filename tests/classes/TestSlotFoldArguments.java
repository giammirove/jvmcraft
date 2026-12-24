import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/FoldTest.java
 * Tests MethodHandles.foldArguments — computes a value from some args and prepends it.
 */
public class TestSlotFoldArguments {

    static int adder(int a, int b, int c) { return a + b + c; }
    static int multer(int x, int q, int r, int s) { return x * q * r * s; }
    static int square(int x) { return x * x; }
    static int addTwo(int a, int b) { return a + b; }

    // Basic foldArguments at position 0: fold computes from args, result prepended
    // foldArguments(multer, 0, adder): adder(3,4,5)=12, multer(12,3,4,5)=720
    public static int testFoldBasic() {
        try {
            MethodHandle mhAdder = lookup().findStatic(TestSlotFoldArguments.class, "adder",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle mhMulter = lookup().findStatic(TestSlotFoldArguments.class, "multer",
                methodType(int.class, int.class, int.class, int.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(mhMulter, 0, mhAdder);
            int r = (int) fold.invoke(3, 4, 5);
            return r == 720 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFoldBasic: " + t); return -99; }
    }

    // foldArguments at position 1
    // adder1(a,b) = a+b; foldArguments(multer, 1, adder1)
    // input (3,4,5): adder1(4,5)=9, multer(3,9,4,5)=540
    static int adder1(int a, int b) { return a + b; }

    public static int testFoldAtPosition1() {
        try {
            MethodHandle mhAdder1 = lookup().findStatic(TestSlotFoldArguments.class, "adder1",
                methodType(int.class, int.class, int.class));
            MethodHandle mhMulter = lookup().findStatic(TestSlotFoldArguments.class, "multer",
                methodType(int.class, int.class, int.class, int.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(mhMulter, 1, mhAdder1);
            int r = (int) fold.invoke(3, 4, 5);
            return r == 540 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFoldAtPosition1: " + t); return -99; }
    }

    // Void combiner: foldArguments with a void combiner just runs side-effect
    static int sideEffect = 0;
    static void remember(int x) { sideEffect = x; }
    static int identity(int x) { return x; }

    public static int testFoldVoidCombiner() {
        try {
            sideEffect = 0;
            MethodHandle target = lookup().findStatic(TestSlotFoldArguments.class, "identity",
                methodType(int.class, int.class));
            MethodHandle combiner = lookup().findStatic(TestSlotFoldArguments.class, "remember",
                methodType(void.class, int.class));
            MethodHandle fold = MethodHandles.foldArguments(target, combiner);
            int r = (int) fold.invoke(42);
            return (r == 42 && sideEffect == 42) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFoldVoidCombiner: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testFoldBasic: " + testFoldBasic());
        System.out.println("testFoldAtPosition1: " + testFoldAtPosition1());
        System.out.println("testFoldVoidCombiner: " + testFoldVoidCombiner());
    }
}
