import java.lang.reflect.*;

public class ProxyMethodTest {
    public interface MyIface {
        void doSomething();
    }

    public static void main(String[] args) {
        try {
            Object proxy = Proxy.newProxyInstance(
                MyIface.class.getClassLoader(),
                new Class[]{MyIface.class},
                (p, method, a) -> {
                    System.out.println("HANDLER: " + method.getName());
                    return null;
                }
            );
            System.out.println("proxy created");
            MyIface m = (MyIface) proxy;
            System.out.println("calling doSomething...");
            m.doSomething();
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
        }
    }
}
