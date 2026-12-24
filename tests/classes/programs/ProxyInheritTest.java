import java.lang.reflect.*;

public class ProxyInheritTest {
    public interface Base {
        void baseMethod();
    }
    public interface Child extends Base {
        void childMethod();
    }

    public static void main(String[] args) {
        try {
            Object proxy = Proxy.newProxyInstance(
                Child.class.getClassLoader(),
                new Class[]{Child.class},
                (p, method, a) -> {
                    System.out.println("HANDLER: " + method.getName());
                    return null;
                }
            );
            System.out.println("proxy created");
            Child c = (Child) proxy;
            System.out.println("calling childMethod...");
            c.childMethod();
            System.out.println("calling baseMethod...");
            c.baseMethod();
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
        }
    }
}
