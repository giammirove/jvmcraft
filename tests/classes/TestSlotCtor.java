import java.lang.reflect.Constructor;

public class TestSlotCtor {
    int a;
    long b;

    public TestSlotCtor(int a, long b) {
        this.a = a;
        this.b = b;
    }

    // Test: basic Long boxing/unboxing roundtrip
    public static int testLongBoxUnbox() {
        Long boxed = Long.valueOf(100L);
        long unboxed = boxed.longValue();
        if (unboxed != 100L) return -1;
        // Via Object cast (like newInstance does)
        Object obj = (Object) Long.valueOf(200L);
        long val = ((Long) obj).longValue();
        if (val != 200L) return -2;
        return 1;
    }

    // Test: reflective constructor with Long arg, verify System.out works after
    public static int testCtorWithLong() {
        try {
            System.out.println("before");
            Constructor<?> ctor = TestSlotCtor.class.getDeclaredConstructor(int.class, long.class);
            Object obj = ctor.newInstance(42, 100L);
            System.out.println("after");
            TestSlotCtor t = (TestSlotCtor) obj;
            if (t.a != 42) return -1;
            if (t.b == 0L) return -20;   // never set
            if (t.b == 42L) return -21;  // got int a instead
            if (t.b != 100L) return -2;  // some other wrong value
            return 1;
        } catch (Throwable e) {
            System.out.println("error: " + e);
            return -3;
        }
    }

    public static void main(String[] args) {
        System.out.println("result: " + testCtorWithLong());
    }
}
