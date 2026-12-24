import java.lang.reflect.Constructor;

public class TestSlotCtor6 {
    int a; long b; Object c; Object d; boolean e; Object f;

    public TestSlotCtor6(int a, long b, Object c, Object d, boolean e, Object f) {
        this.a = a; this.b = b; this.c = c; this.d = d; this.e = e; this.f = f;
    }

    // Verify System.out still works after reflective construction
    public static int testCtor6() {
        try {
            if (System.out == null) return -1;

            Constructor<?> ctor = TestSlotCtor6.class.getDeclaredConstructor(
                int.class, long.class, Object.class, Object.class, boolean.class, Object.class);

            Object obj = ctor.newInstance(42, 100L, "c", "d", true, "f");

            if (System.out == null) return -2;

            TestSlotCtor6 t = (TestSlotCtor6) obj;
            if (t.a != 42) return -10;
            if (t.b != 100L) return -11;
            if (t.e != true) return -12;

            // Try string concat with int+long+Object+boolean (the Ctor6Test pattern)
            String s = t.a + " " + t.b + " " + t.c + " " + t.e;
            if (s == null) return -20;

            // After concat, is System.out still valid?
            if (System.out == null) return -30;

            return 1;
        } catch (Throwable e) {
            return -99;
        }
    }

    // Simpler: just 3 args (int, long, Object) — does this work?
    public TestSlotCtor6(int a, long b, Object c) {
        this.a = a; this.b = b; this.c = c;
    }

    public static int testCtor3() {
        try {
            Constructor<?> ctor = TestSlotCtor6.class.getDeclaredConstructor(
                int.class, long.class, Object.class);
            Object obj = ctor.newInstance(42, 100L, "hello");
            TestSlotCtor6 t = (TestSlotCtor6) obj;
            if (t.a != 42) return -10;
            if (t.b != 100L) return -11;
            if (!"hello".equals(t.c)) return -12;
            if (System.out == null) return -2;
            return 1;
        } catch (Throwable e) {
            return -99;
        }
    }

    // 4 args: int, long, Object, Object
    public TestSlotCtor6(int a, long b, Object c, Object d) {
        this.a = a; this.b = b; this.c = c; this.d = d;
    }

    public static int testCtor4() {
        try {
            Constructor<?> ctor = TestSlotCtor6.class.getDeclaredConstructor(
                int.class, long.class, Object.class, Object.class);
            Object obj = ctor.newInstance(42, 100L, "c", "d");
            TestSlotCtor6 t = (TestSlotCtor6) obj;
            if (t.a != 42) return -10;
            if (t.b != 100L) return -11;
            if (System.out == null) return -2;
            return 1;
        } catch (Throwable e) {
            return -99;
        }
    }

    // 5 args: int, long, Object, Object, boolean
    public TestSlotCtor6(int a, long b, Object c, Object d, boolean e) {
        this.a = a; this.b = b; this.c = c; this.d = d; this.e = e;
    }

    public static int testCtor5() {
        try {
            Constructor<?> ctor = TestSlotCtor6.class.getDeclaredConstructor(
                int.class, long.class, Object.class, Object.class, boolean.class);
            Object obj = ctor.newInstance(42, 100L, "c", "d", true);
            TestSlotCtor6 t = (TestSlotCtor6) obj;
            if (t.a != 42) return -10;
            if (t.b != 100L) return -11;
            if (t.e != true) return -12;
            if (System.out == null) return -2;
            return 1;
        } catch (Throwable e) {
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testCtor3: " + testCtor3());
        System.out.println("testCtor4: " + testCtor4());
        System.out.println("testCtor5: " + testCtor5());
        System.out.println("testCtor6: " + testCtor6());
    }
}
