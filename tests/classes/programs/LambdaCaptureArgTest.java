import java.lang.reflect.*;
public class LambdaCaptureArgTest {
    interface Hello { String greet(String name); }
    public static void main(String[] args) {
        try {
            Hello h = (Hello) Proxy.newProxyInstance(
                Hello.class.getClassLoader(),
                new Class[]{Hello.class},
                (proxy, method, a) -> "Hi " + a[0]);
            System.out.println(h.greet("World"));
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
        }
        System.out.println("DONE");
    }
}
