import java.util.ServiceLoader;

public class ServiceTest {
    public interface MyService { String name(); }
    public static void main(String[] args) {
        // Test basic ServiceLoader with a JDK service
        ServiceLoader<java.nio.charset.spi.CharsetProvider> loader = 
            ServiceLoader.load(java.nio.charset.spi.CharsetProvider.class);
        int count = 0;
        for (java.nio.charset.spi.CharsetProvider p : loader) {
            System.out.println("found: " + p.getClass().getName());
            count++;
        }
        System.out.println("count: " + count);
    }
}
