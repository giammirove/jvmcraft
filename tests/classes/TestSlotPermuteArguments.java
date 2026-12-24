import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/PermuteArgsTest.java
 * Tests MethodHandles.permuteArguments — reorders, duplicates, or drops arguments.
 */
public class TestSlotPermuteArguments {

    static String twoArg(String a, String b) { return a + "+" + b; }
    static int sub(int a, int b) { return a - b; }
    static String threeArg(String a, String b, String c) { return a + b + c; }

    // Swap two arguments
    public static int testPermuteSwap() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotPermuteArguments.class, "twoArg",
                methodType(String.class, String.class, String.class));
            // Swap: reorder(1, 0) means arg0 goes to pos1, arg1 goes to pos0
            MethodHandle swapped = MethodHandles.permuteArguments(mh,
                methodType(String.class, String.class, String.class), 1, 0);
            String r = (String) swapped.invokeExact("X", "Y");
            return "Y+X".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteSwap: " + t); return -99; }
    }

    // Duplicate an argument
    public static int testPermuteDuplicate() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotPermuteArguments.class, "twoArg",
                methodType(String.class, String.class, String.class));
            // (String) -> String: single arg used twice
            MethodHandle dup = MethodHandles.permuteArguments(mh,
                methodType(String.class, String.class), 0, 0);
            String r = (String) dup.invokeExact("Z");
            return "Z+Z".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteDuplicate: " + t); return -99; }
    }

    // Permute with int types (verify non-reference works)
    public static int testPermuteInts() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotPermuteArguments.class, "sub",
                methodType(int.class, int.class, int.class));
            // Swap: sub(b, a) instead of sub(a, b)
            MethodHandle swapped = MethodHandles.permuteArguments(mh,
                methodType(int.class, int.class, int.class), 1, 0);
            int r = (int) swapped.invokeExact(10, 3); // sub(3, 10) = -7
            return r == -7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteInts: " + t); return -99; }
    }

    // Drop an argument via permutation (3 inputs, only use 2)
    public static int testPermuteDrop() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotPermuteArguments.class, "twoArg",
                methodType(String.class, String.class, String.class));
            // 3 inputs (String,String,String) → target gets (arg0, arg2), arg1 dropped
            MethodHandle dropped = MethodHandles.permuteArguments(mh,
                methodType(String.class, String.class, String.class, String.class), 0, 2);
            String r = (String) dropped.invokeExact("A", "B", "C");
            return "A+C".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPermuteDrop: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testPermuteSwap: " + testPermuteSwap());
        System.out.println("testPermuteDuplicate: " + testPermuteDuplicate());
        System.out.println("testPermuteInts: " + testPermuteInts());
        System.out.println("testPermuteDrop: " + testPermuteDrop());
    }
}
