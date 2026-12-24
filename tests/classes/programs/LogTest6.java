public class LogTest6 {
    public static void main(String[] args) {
        try {
            // This is what LogManager.<init> does
            java.util.Properties p = new java.util.Properties();
            System.out.println("props ok");
            java.util.concurrent.locks.ReentrantLock lock = new java.util.concurrent.locks.ReentrantLock();
            System.out.println("lock ok");
            // Try string concat (what LoggerContext uses)
            String s = "test" + ".level";
            System.out.println("concat: " + s);
            System.out.println("ALL OK");
        } catch (Throwable t) {
            System.out.println("ERR: " + t);
        }
    }
}
