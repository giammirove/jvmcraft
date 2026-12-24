public class StaticLoggerTest {
    interface Logger { void warn(String msg); }
    
    // Simulates LogUtils.getLogger() returning null
    static Logger getLogger() { return null; }
    
    static Logger LOG = getLogger();  // null!

    public static String doWork() {
        try {
            LOG.warn("test");  // NPE here
            return "BAD";
        } catch (Throwable t) {
            return "caught: " + t.getClass().getSimpleName();
        }
    }

    public static void main(String[] args) {
        String r = doWork();
        if (!r.startsWith("caught")) throw new RuntimeException("Failed: " + r);
        System.out.println("OK: " + r);
    }
}
