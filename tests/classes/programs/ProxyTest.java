import java.lang.reflect.*;

public class ProxyTest {
    interface Hello {
        String greet(String name);
    }

    public static void main(String[] args) {
        ClassLoader cl = Hello.class.getClassLoader();
        System.out.println("ClassLoader: " + cl);
        System.out.println("CL class: " + (cl != null ? cl.getClass().getName() : "null"));
        
        Hello proxy = (Hello) Proxy.newProxyInstance(
            cl,
            new Class<?>[] { Hello.class },
            (p, method, a) -> "Hello, " + a[0]
        );
        String result = proxy.greet("World");
        if (!"Hello, World".equals(result)) throw new RuntimeException("Failed: " + result);
        System.out.println("OK");
    }
}
