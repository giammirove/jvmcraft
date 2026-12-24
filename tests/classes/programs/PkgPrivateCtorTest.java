import java.lang.reflect.Constructor;

/**
 * Tests package-private constructor access (used by JMX infrastructure)
 * and ManagementFactory.getRuntimeMXBean() functionality.
 */
public class PkgPrivateCtorTest {
    public static void main(String[] args) throws Exception {
        // Test 1: Package-private constructor access via reflection
        Class<?> c = Class.forName("java.lang.management.DefaultPlatformMBeanProvider");
        Constructor<?> ctor = c.getDeclaredConstructor();
        ctor.setAccessible(true);
        Object provider = ctor.newInstance();
        System.out.println("provider: " + provider.getClass().getName());

        // Test 2: ManagementFactory.getRuntimeMXBean() works
        java.lang.management.RuntimeMXBean rt = java.lang.management.ManagementFactory.getRuntimeMXBean();
        System.out.println("startTime: " + rt.getStartTime());
        System.out.println("OK");
    }
}
