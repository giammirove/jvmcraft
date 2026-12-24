import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;
import java.util.*;

/**
 * Direct port of openjdk-src/test/jdk/java/lang/invoke/JavaDocExamplesTest.java
 * Tests the examples from the MethodHandle JavaDoc.
 */
public class TestSlotJavaDocExamples {
    static final Lookup LOOKUP = lookup();
    static final MethodHandle CONCAT, HASHCODE, ADD, SUB;
    static {
        try {
            CONCAT = LOOKUP.findVirtual(String.class, "concat", methodType(String.class, String.class));
            HASHCODE = LOOKUP.findVirtual(Object.class, "hashCode", methodType(int.class));
            ADD = LOOKUP.findStatic(TestSlotJavaDocExamples.class, "add", methodType(int.class, int.class, int.class));
            SUB = LOOKUP.findStatic(TestSlotJavaDocExamples.class, "sub", methodType(int.class, int.class, int.class));
        } catch (Exception e) { throw new RuntimeException(e); }
    }
    static int add(int x, int y) { return x + y; }
    static int sub(int x, int y) { return x - y; }

    // From testMisc: basic findVirtual + invokeExact
    public static int testFindVirtualInvokeExact() {
        try {
            if (!"xy".equals((String) CONCAT.invokeExact("x", "y"))) return -1;
            if ("xy".hashCode() != (int) HASHCODE.invokeExact((Object)"xy")) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testFindVirtualInvokeExact: " + t); return -99; }
    }

    // From testFindVirtual: interface method + constructor
    public static int testFindVirtualInterface() {
        try {
            MethodHandle MH_subSequence = publicLookup().findVirtual(CharSequence.class,
                "subSequence", methodType(CharSequence.class, int.class, int.class));
            if (!"def".equals(MH_subSequence.invoke("abcdefghi", 3, 6).toString())) return -1;

            MethodHandle MH_newString = publicLookup().findConstructor(String.class, methodType(void.class));
            if (!"".equals((String) MH_newString.invokeExact())) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testFindVirtualInterface: " + t); return -99; }
    }

    // From testPermuteArguments: swap, duplicate
    public static int testPermuteArguments() {
        try {
            MethodHandle rsub = permuteArguments(SUB, methodType(int.class, int.class, int.class), 1, 0);
            if ((int) rsub.invokeExact(1, 100) != 99) return -1;

            MethodHandle twice = permuteArguments(ADD, methodType(int.class, int.class), 0, 0);
            if ((int) twice.invokeExact(21) != 42) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testPermuteArguments: " + t); return -99; }
    }

    // From testDropArguments: various drop positions
    public static int testDropArguments() {
        try {
            MethodHandle d0 = dropArguments(CONCAT, 0, String.class);
            if (!"yz".equals((String) d0.invokeExact("x", "y", "z"))) return -1;

            MethodHandle d1 = dropArguments(CONCAT, 1, String.class);
            if (!"xz".equals((String) d1.invokeExact("x", "y", "z"))) return -2;

            MethodHandle d2 = dropArguments(CONCAT, 2, String.class);
            if (!"xy".equals((String) d2.invokeExact("x", "y", "z"))) return -3;

            MethodHandle d12 = dropArguments(CONCAT, 1, int.class, boolean.class);
            if (!"xz".equals((String) d12.invokeExact("x", 12, true, "z"))) return -4;
            return 1;
        } catch (Throwable t) { System.out.println("testDropArguments: " + t); return -99; }
    }

    // From testFilterArguments
    public static int testFilterArguments() {
        try {
            MethodHandle upcase = LOOKUP.findVirtual(String.class, "toUpperCase", methodType(String.class));
            MethodHandle cat = CONCAT;
            // filter(cat, 1, upcase) => cat(a, upcase(b))
            MethodHandle catUp = filterArguments(cat, 1, upcase);
            if (!"xY".equals((String) catUp.invokeExact("x", "y"))) return -1;

            // filter both: cat(upcase(a), upcase(b))
            MethodHandle catBothUp = filterArguments(cat, 0, upcase, upcase);
            if (!"XY".equals((String) catBothUp.invokeExact("x", "y"))) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testFilterArguments: " + t); return -99; }
    }

    // From testFoldArguments
    public static int testFoldArguments() {
        try {
            // From JavaDoc: fold = foldArguments(combiner, target)
            // target = cat(String, String) => String
            // combiner = upcase(String) => String — consumes first arg, result prepended
            MethodHandle upcase = LOOKUP.findVirtual(String.class, "toUpperCase", methodType(String.class));
            MethodHandle cat3 = LOOKUP.findStatic(TestSlotJavaDocExamples.class, "cat3",
                methodType(String.class, String.class, String.class, String.class));
            // fold(cat3, 0, upcase): cat3(upcase(a), a, b) — combiner result is new first arg
            MethodHandle fold = foldArguments(cat3, upcase);
            // fold("hello", "world") => cat3(upcase("hello"), "hello", "world") = "HELLO/hello/world"
            String r = (String) fold.invoke("hello", "world");
            if (!"HELLO/hello/world".equals(r)) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testFoldArguments: " + t); return -99; }
    }
    static String cat3(String a, String b, String c) { return a + "/" + b + "/" + c; }

    // From testAsSpreader
    public static int testAsSpreader() {
        try {
            MethodHandle equals = publicLookup().findVirtual(String.class,
                "equals", methodType(boolean.class, Object.class));
            // equals.asSpreader(Object[].class, 2) takes Object[] and spreads
            // Actually: equals(String, Object) — let's use ADD
            MethodHandle add = ADD;
            MethodHandle addSpreader = add.asSpreader(int[].class, 2);
            int r = (int) addSpreader.invoke(new int[]{3, 7});
            if (r != 10) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testAsSpreader: " + t); return -99; }
    }

    // From testAsCollector
    public static int testAsCollector() {
        try {
            MethodHandle deepToString = publicLookup().findStatic(Arrays.class,
                "deepToString", methodType(String.class, Object[].class));
            MethodHandle ts3 = deepToString.asCollector(Object[].class, 3);
            if (!"[a, b, c]".equals((String) ts3.invokeExact((Object)"a", (Object)"b", (Object)"c"))) return -1;

            MethodHandle ts0 = deepToString.asCollector(Object[].class, 0);
            if (!"[]".equals((String) ts0.invokeExact())) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("testAsCollector: " + t); return -99; }
    }

    // From testMethodHandlesSummary: identity and constant
    public static int testIdentityAndConstant() {
        try {
            MethodHandle id = identity(int.class);
            if ((int) id.invokeExact(42) != 42) return -1;

            MethodHandle konst = constant(int.class, 99);
            if ((int) konst.invokeExact() != 99) return -2;

            MethodHandle zero = MethodHandles.zero(int.class);
            if ((int) zero.invokeExact() != 0) return -3;

            MethodHandle empty = MethodHandles.empty(methodType(void.class));
            empty.invokeExact(); // should not throw
            return 1;
        } catch (Throwable t) { System.out.println("testIdentityAndConstant: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("findVirtualInvokeExact: " + testFindVirtualInvokeExact());
        System.out.println("findVirtualInterface: " + testFindVirtualInterface());
        System.out.println("permuteArguments: " + testPermuteArguments());
        System.out.println("dropArguments: " + testDropArguments());
        System.out.println("filterArguments: " + testFilterArguments());
        System.out.println("foldArguments: " + testFoldArguments());
        System.out.println("asSpreader: " + testAsSpreader());
        System.out.println("asCollector: " + testAsCollector());
        System.out.println("identityAndConstant: " + testIdentityAndConstant());
    }
}
