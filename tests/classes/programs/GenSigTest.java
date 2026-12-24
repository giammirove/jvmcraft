import java.lang.reflect.*;
import java.util.List;

public class GenSigTest {
    public static <T> List<T> genericMethod(T item) { return List.of(item); }
    public static String normalMethod() { return "hi"; }
    
    public static void main(String[] args) {
        for (Method m : GenSigTest.class.getDeclaredMethods()) {
            String sig = null;
            try {
                // This calls getGenericSignature() internally
                Type ret = m.getGenericReturnType();
                System.out.println(m.getName() + " -> " + ret);
            } catch (Exception e) {
                System.out.println(m.getName() + " ERROR: " + e);
            }
        }
        System.out.println("OK");
    }
}
