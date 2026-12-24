import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/DropArgumentsTest.java
 * Tests MethodHandles.dropArguments and dropArgumentsToMatch.
 */
public class TestSlotDropArguments {

    static String cat(String a, String b) { return a + b; }

    // Basic dropArguments: insert ignored parameters
    public static int testDropArguments() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotDropArguments.class, "cat",
                methodType(String.class, String.class, String.class));
            // Drop an int at position 1: (String, int, String) -> String
            MethodHandle dropped = MethodHandles.dropArguments(mh, 1, int.class);
            String r = (String) dropped.invokeExact("Hello", 42, "World");
            return "HelloWorld".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testDropArguments: " + t); return -99; }
    }

    // dropArgumentsToMatch: match a larger parameter list
    public static int testDropArgumentsToMatch() {
        try {
            MethodHandle cat = lookup().findVirtual(String.class, "concat",
                methodType(String.class, String.class));
            MethodType bigType = cat.type().insertParameterTypes(0, String.class, String.class, int.class);
            MethodHandle d0 = MethodHandles.dropArgumentsToMatch(cat, 0, bigType.parameterList(), 3);
            String r = (String) d0.invokeExact("m", "n", 1, "x", "y");
            return "xy".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testDropArgumentsToMatch: " + t); return -99; }
    }

    // Drop multiple arguments at different positions
    public static int testDropMultiple() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotDropArguments.class, "cat",
                methodType(String.class, String.class, String.class));
            // Drop (int, long) at position 0: (int, long, String, String) -> String
            MethodHandle dropped = MethodHandles.dropArguments(mh, 0, int.class, long.class);
            String r = (String) dropped.invokeExact(99, 100L, "A", "B");
            return "AB".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testDropMultiple: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testDropArguments: " + testDropArguments());
        System.out.println("testDropArgumentsToMatch: " + testDropArgumentsToMatch());
        System.out.println("testDropMultiple: " + testDropMultiple());
    }
}
