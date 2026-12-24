import java.security.AccessController;
import java.security.PrivilegedAction;

// Test: anonymous class PrivilegedAction (like LogManager$1)
public class LogTest4 {
    public static void main(String[] args) {
        Object result = AccessController.doPrivileged(new PrivilegedAction<Object>() {
            public Object run() {
                System.out.println("inside run");
                return "from-anon";
            }
        });
        System.out.println("result: " + result);
    }
}
