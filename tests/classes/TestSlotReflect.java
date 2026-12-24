import java.lang.reflect.*;

/**
 * Isolate the exact point where Long values get lost in reflective construction.
 * Each test narrows down the MH chain path.
 */
public class TestSlotReflect {

    // === Step 0: Verify Long.valueOf cache works ===
    public static int testLongValueOfCache() {
        Long a = Long.valueOf(100L);
        if (a.longValue() != 100L) return -1;
        Long b = Long.valueOf(0L);
        if (b.longValue() != 0L) return -2;
        Long c = Long.valueOf(-1L);
        if (c.longValue() != -1L) return -3;
        return 1;
    }

    // === Step 1: Method.invoke with Long return ===
    public static long returnLong() { return 100L; }

    public static int testMethodInvokeLongReturn() throws Exception {
        Method m = TestSlotReflect.class.getDeclaredMethod("returnLong");
        Object result = m.invoke(null);
        if (result == null) return -10;
        if (!(result instanceof Long)) return -11;
        long val = ((Long) result).longValue();
        if (val == 0L) return -12;  // boxed Long has value 0
        if (val != 100L) return -13;
        return 1;
    }

    // === Step 2: Method.invoke with Long arg ===
    public static long identity(long x) { return x; }

    public static int testMethodInvokeLongArg() throws Exception {
        Method m = TestSlotReflect.class.getDeclaredMethod("identity", long.class);
        Object result = m.invoke(null, 100L);
        long val = ((Long) result).longValue();
        if (val != 100L) return -1;
        return 1;
    }

    // === Step 3: Method.invoke with int + long args ===
    public static long addIntLong(int a, long b) { return a + b; }

    public static int testMethodInvokeIntAndLong() throws Exception {
        Method m = TestSlotReflect.class.getDeclaredMethod("addIntLong", int.class, long.class);
        Object result = m.invoke(null, 42, 100L);
        long val = ((Long) result).longValue();
        if (val != 142L) return -1;
        return 1;
    }

    // === Step 4: Constructor with just Long ===
    long value;
    public TestSlotReflect(long v) { this.value = v; }

    public static int testCtorLongOnly() throws Exception {
        Constructor<?> c = TestSlotReflect.class.getDeclaredConstructor(long.class);
        Object obj = c.newInstance(100L);
        TestSlotReflect t = (TestSlotReflect) obj;
        if (t.value != 100L) return -1;
        return 1;
    }

    // === Step 5: Constructor with int + long (the failing case) ===
    int intVal;
    long longVal;
    public TestSlotReflect(int a, long b) { this.intVal = a; this.longVal = b; }

    public static int testCtorIntLong() throws Exception {
        Constructor<?> c = TestSlotReflect.class.getDeclaredConstructor(int.class, long.class);
        Object obj = c.newInstance(42, 100L);
        TestSlotReflect t = (TestSlotReflect) obj;
        if (t.intVal != 42) return -2;
        if (t.longVal != 100L) return -3;
        return 1;
    }

    // === Step 6: Constructor with long + int (reversed) ===
    public TestSlotReflect(long a, int b) { this.longVal = a; this.intVal = b; }

    public static int testCtorLongInt() throws Exception {
        Constructor<?> c = TestSlotReflect.class.getDeclaredConstructor(long.class, int.class);
        Object obj = c.newInstance(100L, 42);
        TestSlotReflect t = (TestSlotReflect) obj;
        if (t.longVal != 100L) return -2;
        if (t.intVal != 42) return -3;
        return 1;
    }

    public static void main(String[] args) throws Exception {
        System.out.println("testLongValueOfCache: " + testLongValueOfCache());
        System.out.println("testMethodInvokeLongReturn: " + testMethodInvokeLongReturn());
        System.out.println("testMethodInvokeLongArg: " + testMethodInvokeLongArg());
        System.out.println("testMethodInvokeIntAndLong: " + testMethodInvokeIntAndLong());
        System.out.println("testCtorLongOnly: " + testCtorLongOnly());
        System.out.println("testCtorIntLong: " + testCtorIntLong());
        System.out.println("testCtorLongInt: " + testCtorLongInt());
    }
}
