import java.lang.reflect.Constructor;

// Minimal test: DirectByteBufferR(int) - 1 param constructor
public class CtorDBBR3 {
    public static void main(String[] args) {
        try {
            Class<?> clazz = Class.forName("java.nio.DirectByteBufferR");
            Constructor<?> ctor = clazz.getDeclaredConstructor(int.class);
            ctor.setAccessible(true);
            Object result = ctor.newInstance(100);
            System.out.println("OK: " + result.getClass().getName());
        } catch (Exception e) {
            System.out.println("ERROR: " + e.getClass().getName());
            if (e.getCause() != null) {
                System.out.println("CAUSE: " + e.getCause().getClass().getName() + ": " + e.getCause().getMessage());
            }
        }
    }
}
