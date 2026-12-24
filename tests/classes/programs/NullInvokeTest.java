public class NullInvokeTest {
    interface Logger {
        void warn(String msg);
    }

    public static String test() {
        Logger log = null;
        try {
            log.warn("hello");  // should throw NPE
            return "BAD: no exception";
        } catch (Throwable t) {
            return "OK: " + t.getClass().getSimpleName();
        }
    }

    public static void main(String[] args) {
        String result = test();
        if (!result.startsWith("OK")) throw new RuntimeException(result);
        System.out.println(result);
    }
}
