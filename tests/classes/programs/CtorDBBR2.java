import java.lang.reflect.Constructor;
import java.io.FileDescriptor;
import java.nio.MappedByteBuffer;

// Reproduces exactly what sun.nio.ch.Util.newMappedByteBufferR does
public class CtorDBBR2 {
    public static void main(String[] args) {
        try {
            Class<?> clazz = Class.forName("java.nio.DirectByteBufferR");
            Constructor<?> ctor = clazz.getDeclaredConstructor(
                int.class, long.class, FileDescriptor.class, Runnable.class, boolean.class,
                Class.forName("java.lang.foreign.MemorySegment"));
            ctor.setAccessible(true);
            Object result = ctor.newInstance(100, 0x1000L, new FileDescriptor(), null, false, null);
            System.out.println("OK: " + result.getClass().getName());
        } catch (Exception e) {
            System.out.println("ERROR: " + e.getClass().getName() + ": " + e.getMessage());
            if (e.getCause() != null) {
                System.out.println("CAUSE: " + e.getCause().getClass().getName() + ": " + e.getCause().getMessage());
                e.getCause().printStackTrace(System.out);
            }
        }
    }
}
