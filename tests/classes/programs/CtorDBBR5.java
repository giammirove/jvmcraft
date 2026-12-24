import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;

// Isolate the DirectByteBufferR 6-param constructor failure
public class CtorDBBR5 {
    public static void main(String[] args) {
        try {
            Class<?> c = Class.forName("java.nio.DirectByteBufferR");
            Constructor<?> ctor = c.getDeclaredConstructor(
                int.class, long.class, java.io.FileDescriptor.class,
                Runnable.class, boolean.class, Class.forName("java.lang.foreign.MemorySegment"));
            ctor.setAccessible(true);
            Object r = ctor.newInstance(100, 0x1000L, new java.io.FileDescriptor(), null, false, null);
            System.out.println("OK");
        } catch (InvocationTargetException e) {
            Throwable cause = e.getCause();
            if (cause != null) {
                System.out.println("ITE cause: " + cause.getClass().getName() + ": " + cause.getMessage());
            } else {
                System.out.println("ITE no cause, msg=" + e.getMessage());
            }
        } catch (Exception e) {
            System.out.println("EX: " + e.getClass().getName() + ": " + e.getMessage());
        }
    }
}
