import java.lang.invoke.*;

/**
 * Additional VarHandle tests — getAndSet, getAndAdd, compareAndExchange, fences.
 */
public class TestSlotVarHandle2 {

    int counter = 0;
    volatile int volatileField = 0;
    long longField = 0L;

    static final VarHandle VH_COUNTER;
    static final VarHandle VH_VOLATILE;
    static final VarHandle VH_LONG;

    static {
        try {
            VH_COUNTER = MethodHandles.lookup().findVarHandle(TestSlotVarHandle2.class, "counter", int.class);
            VH_VOLATILE = MethodHandles.lookup().findVarHandle(TestSlotVarHandle2.class, "volatileField", int.class);
            VH_LONG = MethodHandles.lookup().findVarHandle(TestSlotVarHandle2.class, "longField", long.class);
        } catch (Exception e) { throw new ExceptionInInitializerError(e); }
    }

    // getAndSet: atomically set and return old value
    public static int testGetAndSet() {
        try {
            TestSlotVarHandle2 obj = new TestSlotVarHandle2();
            obj.counter = 10;
            int old = (int) VH_COUNTER.getAndSet(obj, 20);
            return (old == 10 && obj.counter == 20) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGetAndSet: " + t); return -99; }
    }

    // getAndAdd: atomically add and return old value
    public static int testGetAndAdd() {
        try {
            TestSlotVarHandle2 obj = new TestSlotVarHandle2();
            obj.counter = 5;
            int old = (int) VH_COUNTER.getAndAdd(obj, 3);
            return (old == 5 && obj.counter == 8) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGetAndAdd: " + t); return -99; }
    }

    // compareAndExchange: returns witness value
    public static int testCompareAndExchange() {
        try {
            TestSlotVarHandle2 obj = new TestSlotVarHandle2();
            obj.counter = 42;
            int witness = (int) VH_COUNTER.compareAndExchange(obj, 42, 100);
            boolean success = (witness == 42 && obj.counter == 100);
            // Failed CAS: returns current value
            int witness2 = (int) VH_COUNTER.compareAndExchange(obj, 999, 0);
            boolean failed = (witness2 == 100 && obj.counter == 100);
            return (success && failed) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCompareAndExchange: " + t); return -99; }
    }

    // Volatile access modes: getVolatile / setVolatile
    public static int testVolatileAccess() {
        try {
            TestSlotVarHandle2 obj = new TestSlotVarHandle2();
            VH_VOLATILE.setVolatile(obj, 77);
            int r = (int) VH_VOLATILE.getVolatile(obj);
            return r == 77 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testVolatileAccess: " + t); return -99; }
    }

    // Long field CAS
    public static int testLongCAS() {
        try {
            TestSlotVarHandle2 obj = new TestSlotVarHandle2();
            obj.longField = 1000L;
            boolean ok = VH_LONG.compareAndSet(obj, 1000L, 2000L);
            return (ok && obj.longField == 2000L) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testLongCAS: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testGetAndSet: " + testGetAndSet());
        System.out.println("testGetAndAdd: " + testGetAndAdd());
        System.out.println("testCompareAndExchange: " + testCompareAndExchange());
        System.out.println("testVolatileAccess: " + testVolatileAccess());
        System.out.println("testLongCAS: " + testLongCAS());
    }
}
