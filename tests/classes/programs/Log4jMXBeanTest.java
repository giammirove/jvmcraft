/**
 * Reproduces Log4j OnStartupTriggeringPolicy's ManagementFactory error.
 * Uses the EXACT same reflection path as Log4j.
 */
public class Log4jMXBeanTest {
    public static void main(String[] args) throws Exception {
        // Same reflection code as OnStartupTriggeringPolicy
        Class<?> mfClass = Class.forName("java.lang.management.ManagementFactory");
        java.lang.reflect.Method getRuntimeMethod = mfClass.getMethod("getRuntimeMXBean");
        Object runtime = getRuntimeMethod.invoke(null);
        if (runtime == null) {
            throw new RuntimeException("getRuntimeMXBean returned null");
        }
        Class<?> rtClass = runtime.getClass();
        java.lang.reflect.Method getStartTimeMethod = rtClass.getMethod("getStartTime");
        Object startTime = getStartTimeMethod.invoke(runtime);
        System.out.println("startTime: " + startTime);
        System.out.println("OK");
    }
}
