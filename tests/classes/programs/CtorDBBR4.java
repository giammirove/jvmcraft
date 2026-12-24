import java.lang.reflect.Constructor;

// Test: trigger invokeImpl default case (paramCount > 3) with a simple class
// Then test with DirectByteBufferR 6-param
public class CtorDBBR4 {
    public static void main(String[] args) {
        try {
            // Test 1: 4-param custom class (triggers default case)
            Class<?> c1 = Class.forName("CtorDBBR4$Inner");
            Constructor<?> ctor1 = c1.getDeclaredConstructor(int.class, long.class, Object.class, boolean.class);
            ctor1.setAccessible(true);
            Object r1 = ctor1.newInstance(42, 100L, "hello", true);
            System.out.println("T1: " + r1);
        } catch (Exception e) {
            System.out.println("T1-ERR: " + e.getClass().getName());
            if (e.getCause() != null) System.out.println("  CAUSE: " + e.getCause());
        }
        try {
            // Test 2: DirectByteBufferR 6-param
            Class<?> c2 = Class.forName("java.nio.DirectByteBufferR");
            Constructor<?> ctor2 = c2.getDeclaredConstructor(
                int.class, long.class, java.io.FileDescriptor.class,
                Runnable.class, boolean.class, Class.forName("java.lang.foreign.MemorySegment"));
            ctor2.setAccessible(true);
            Object r2 = ctor2.newInstance(100, 0x1000L, new java.io.FileDescriptor(), null, false, null);
            System.out.println("T2: OK " + r2.getClass().getName());
        } catch (Exception e) {
            System.out.println("T2-ERR: " + e.getClass().getName());
            if (e.getCause() != null) System.out.println("  CAUSE: " + e.getCause());
        }
    }
    static class Inner {
        int a; long b; Object c; boolean d;
        Inner(int a, long b, Object c, boolean d) { this.a=a; this.b=b; this.c=c; this.d=d; }
        public String toString() { return a + " " + b + " " + c + " " + d; }
    }
}
