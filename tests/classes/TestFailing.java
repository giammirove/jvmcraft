import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * Systematically test patterns that might break our MH dispatch.
 * Each test exercises a progressively harder pattern.
 */
public class TestFailing {
    static int add(int a, int b) { return a + b; }
    static String greet(String name) { return "Hi " + name; }
    String field = "init";

    // 1: MutableCallSite with dynamicInvoker
    public static int testMutableCallSite() {
        try {
            MethodHandle mh1 = lookup().findStatic(TestFailing.class, "add", methodType(int.class, int.class, int.class));
            MethodHandle mh2 = lookup().findStatic(TestFailing.class, "greet", methodType(String.class, String.class));
            MutableCallSite cs = new MutableCallSite(methodType(int.class, int.class, int.class));
            cs.setTarget(mh1);
            MethodHandle invoker = cs.dynamicInvoker();
            int r = (int) invoker.invokeExact(3, 4);
            if (r != 7) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("1: " + t); return -99; }
    }

    // 2: catchException 
    public static int testCatchException() {
        try {
            MethodHandle parser = lookup().findStatic(Integer.class, "parseInt", methodType(int.class, String.class));
            MethodHandle fallback = lookup().findStatic(TestFailing.class, "fallback", methodType(int.class, NumberFormatException.class, String.class));
            MethodHandle safe = MethodHandles.catchException(parser, NumberFormatException.class, fallback);
            int r1 = (int) safe.invokeExact("42");
            if (r1 != 42) return -1;
            int r2 = (int) safe.invokeExact("bad");
            if (r2 != -1) return -2;
            return 1;
        } catch (Throwable t) { System.out.println("2: " + t); return -99; }
    }
    static int fallback(NumberFormatException e, String s) { return -1; }

    // 3: insertArguments at different positions
    public static int testInsertArguments() {
        try {
            MethodHandle add = lookup().findStatic(TestFailing.class, "add3", methodType(int.class, int.class, int.class, int.class));
            // insert middle arg
            MethodHandle bound = MethodHandles.insertArguments(add, 1, 100);
            int r = (int) bound.invokeExact(1, 2); // add3(1, 100, 2) = 103
            if (r != 103) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("3: " + t); return -99; }
    }
    static int add3(int a, int b, int c) { return a + b + c; }

    // 4: exactInvoker / invoker
    public static int testExactInvoker() {
        try {
            MethodType mt = methodType(int.class, int.class, int.class);
            MethodHandle invoker = MethodHandles.exactInvoker(mt);
            MethodHandle add = lookup().findStatic(TestFailing.class, "add", mt);
            // invoker takes (MethodHandle, int, int) -> int
            int r = (int) invoker.invokeExact(add, 5, 6);
            if (r != 11) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("4: " + t); return -99; }
    }

    // 5: collectArguments
    public static int testCollectArguments() {
        try {
            MethodHandle greet = lookup().findStatic(TestFailing.class, "greet", methodType(String.class, String.class));
            MethodHandle strlen = lookup().findVirtual(String.class, "length", methodType(int.class));
            // collect: strlen(greet(name)) => length of greeting
            MethodHandle composed = MethodHandles.collectArguments(strlen, 0, greet);
            int r = (int) composed.invoke("World"); // "Hi World".length() = 8
            if (r != 8) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("5: " + t); return -99; }
    }

    // 6: Field setter invoked from different classes (cross-class accessor reuse)
    public static int testCrossClassFieldSet() {
        try {
            java.lang.reflect.Field f = TestFailing.class.getDeclaredField("field");
            f.setAccessible(true);
            TestFailing obj1 = new TestFailing();
            f.set(obj1, "modified1");
            if (!"modified1".equals(obj1.field)) return -1;
            TestFailing obj2 = new TestFailing();
            f.set(obj2, "modified2");
            if (!"modified2".equals(obj2.field)) return -2;
            if (!"modified1".equals(obj1.field)) return -3;
            return 1;
        } catch (Throwable t) { System.out.println("6: " + t); return -99; }
    }

    // 7: countedLoop (from MethodHandles.countedLoop)
    public static int testCountedLoop() {
        try {
            // sum from 0 to n: init=0, body=(i,sum)->sum+i
            MethodHandle init = MethodHandles.zero(int.class); // () -> 0
            MethodHandle body = lookup().findStatic(TestFailing.class, "addToSum", methodType(int.class, int.class, int.class));
            MethodHandle end = MethodHandles.identity(int.class); // n -> n
            MethodHandle loop = MethodHandles.countedLoop(end, init, body);
            // loop(5) => sum(0..4) = 0+1+2+3+4 = 10
            int r = (int) loop.invoke(5);
            if (r != 10) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("7: " + t); return -99; }
    }
    static int addToSum(int i, int sum) { return sum + i; }

    // 8: MethodHandle.asFixedArity + invokeWithArguments 
    public static int testAsFixedArity() {
        try {
            MethodHandle asList = publicLookup().findStatic(java.util.Arrays.class, "asList", methodType(java.util.List.class, Object[].class));
            MethodHandle fixed = asList.asFixedArity();
            Object r = fixed.invokeWithArguments((Object) new Object[]{"a", "b", "c"});
            if (!"[a, b, c]".equals(r.toString())) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("8: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("mutableCallSite: " + testMutableCallSite());
        System.out.println("catchException: " + testCatchException());
        System.out.println("insertArguments: " + testInsertArguments());
        System.out.println("exactInvoker: " + testExactInvoker());
        System.out.println("collectArguments: " + testCollectArguments());
        System.out.println("crossClassFieldSet: " + testCrossClassFieldSet());
        System.out.println("countedLoop: " + testCountedLoop());
        System.out.println("asFixedArity: " + testAsFixedArity());
    }
}
