import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/LoopCombinatorTest.java
 * Tests whileLoop, doWhileLoop, iteratedLoop.
 */
public class TestSlotLoopCombinator {

    static boolean lessThan10(int state) { return state < 10; }
    static int increment(int state) { return state + 1; }
    static int initZero() { return 0; }

    // whileLoop: while(pred(state)) { state = step(state) } return state
    public static int testWhileLoop() {
        try {
            MethodHandle init = lookup().findStatic(TestSlotLoopCombinator.class, "initZero",
                methodType(int.class));
            MethodHandle pred = lookup().findStatic(TestSlotLoopCombinator.class, "lessThan10",
                methodType(boolean.class, int.class));
            MethodHandle body = lookup().findStatic(TestSlotLoopCombinator.class, "increment",
                methodType(int.class, int.class));
            MethodHandle loop = MethodHandles.whileLoop(init, pred, body);
            int r = (int) loop.invoke();
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("whileLoop: " + t); return -99; }
    }

    // doWhileLoop: do { state = step(state) } while(pred(state)) return state
    static boolean lessThan5(int state) { return state < 5; }

    public static int testDoWhileLoop() {
        try {
            MethodHandle init = lookup().findStatic(TestSlotLoopCombinator.class, "initZero",
                methodType(int.class));
            MethodHandle pred = lookup().findStatic(TestSlotLoopCombinator.class, "lessThan5",
                methodType(boolean.class, int.class));
            MethodHandle body = lookup().findStatic(TestSlotLoopCombinator.class, "increment",
                methodType(int.class, int.class));
            MethodHandle loop = MethodHandles.doWhileLoop(init, body, pred);
            int r = (int) loop.invoke();
            return r == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("doWhileLoop: " + t); return -99; }
    }

    // countedLoop with external parameter: sum 0..n
    static int addToSum(int counter, int sum) { return sum + counter; }

    public static int testCountedLoopParam() {
        try {
            MethodHandle end = MethodHandles.identity(int.class);
            MethodHandle init = MethodHandles.zero(int.class);
            MethodHandle body = lookup().findStatic(TestSlotLoopCombinator.class, "addToSum",
                methodType(int.class, int.class, int.class));
            MethodHandle loop = MethodHandles.countedLoop(end, init, body);
            // loop(10) => sum(0..9) = 45
            int r = (int) loop.invoke(10);
            return r == 45 ? 1 : -1;
        } catch (Throwable t) { System.out.println("countedLoopParam: " + t); return -99; }
    }

    // whileLoop with external parameter: accumulate until limit
    static boolean belowLimit(int state, int limit) { return state < limit; }
    static int incrementWithParam(int state, int limit) { return state + 1; }
    static int initWithParam(int limit) { return 0; }

    public static int testWhileLoopWithParam() {
        try {
            MethodHandle init = lookup().findStatic(TestSlotLoopCombinator.class, "initWithParam",
                methodType(int.class, int.class));
            MethodHandle pred = lookup().findStatic(TestSlotLoopCombinator.class, "belowLimit",
                methodType(boolean.class, int.class, int.class));
            MethodHandle body = lookup().findStatic(TestSlotLoopCombinator.class, "incrementWithParam",
                methodType(int.class, int.class, int.class));
            MethodHandle loop = MethodHandles.whileLoop(init, pred, body);
            int r = (int) loop.invoke(7);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("whileLoopWithParam: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("whileLoop: " + testWhileLoop());
        System.out.println("doWhileLoop: " + testDoWhileLoop());
        System.out.println("countedLoopParam: " + testCountedLoopParam());
        System.out.println("whileLoopWithParam: " + testWhileLoopWithParam());
    }
}
