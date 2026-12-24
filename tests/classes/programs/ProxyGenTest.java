import java.lang.reflect.*;
import com.sun.jna.platform.mac.CoreFoundation;

public class ProxyGenTest {
    public static void main(String[] args) {
        try {
            // Check what getMethods returns for CoreFoundation
            Method[] methods = CoreFoundation.class.getMethods();
            System.out.println("CoreFoundation.getMethods() count=" + methods.length);
            boolean found = false;
            for (Method m : methods) {
                if (m.getName().equals("CFRelease")) {
                    found = true;
                    System.out.println("FOUND CFRelease in getMethods()");
                }
            }
            if (!found) {
                System.out.println("CFRelease NOT in getMethods()!");
            }

            // Check getDeclaredMethods
            Method[] decl = CoreFoundation.class.getDeclaredMethods();
            System.out.println("CoreFoundation.getDeclaredMethods() count=" + decl.length);
            for (Method m : decl) {
                if (m.getName().equals("CFRelease")) {
                    System.out.println("FOUND CFRelease in getDeclaredMethods()");
                }
            }

            // Now create the proxy and check its methods
            CoreFoundation cf = CoreFoundation.INSTANCE;
            System.out.println("INSTANCE class=" + cf.getClass().getName());
            Method[] proxyMethods = cf.getClass().getDeclaredMethods();
            System.out.println("proxy getDeclaredMethods count=" + proxyMethods.length);
            boolean proxyHas = false;
            for (Method m : proxyMethods) {
                if (m.getName().equals("CFRelease")) {
                    proxyHas = true;
                }
            }
            System.out.println("proxy has CFRelease: " + proxyHas);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
        }
    }
}
