import java.security.AccessController;
import java.security.PrivilegedAction;

public class PrivTest {
    public static void main(String[] args) {
        Object result = AccessController.doPrivileged((PrivilegedAction<Object>) () -> {
            System.out.println("inside doPrivileged");
            return "hello";
        });
        System.out.println("result: " + result);
    }
}
