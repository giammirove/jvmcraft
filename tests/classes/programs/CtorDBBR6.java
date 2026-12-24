import java.lang.reflect.Constructor;

// Test: DirectByteBufferR 6-param - print the actual error from inside
public class CtorDBBR6 {
    public static void main(String[] args) {
        try {
            Class<?> c = Class.forName("java.nio.DirectByteBufferR");
            Constructor<?> ctor = c.getDeclaredConstructor(
                int.class, long.class, java.io.FileDescriptor.class,
                Runnable.class, boolean.class, Class.forName("java.lang.foreign.MemorySegment"));
            ctor.setAccessible(true);
            Object result = ctor.newInstance(100, 0x1000L, new java.io.FileDescriptor(), null, false, null);
            System.out.println("OK: " + result.getClass().getName());
        } catch (java.lang.reflect.InvocationTargetException e) {
            Throwable t = e.getTargetException();
            if (t != null) {
                System.out.println("TARGET: " + t.getClass().getName() + ": " + t.getMessage());
            } else {
                System.out.println("ITE no target");
            }
        } catch (Throwable e) {
            System.out.println("ERR: " + e.getClass().getName() + ": " + e.getMessage());
        }
    }
}
