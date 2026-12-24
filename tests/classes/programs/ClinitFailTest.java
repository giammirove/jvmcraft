public class ClinitFailTest {
    static class BadInit {
        static Object obj = initFail();
        static Object initFail() { throw new RuntimeException("clinit failed"); }
    }

    public static void main(String[] args) {
        // First access should throw ExceptionInInitializerError
        try {
            Object o = BadInit.obj;
            throw new RuntimeException("Should have thrown");
        } catch (ExceptionInInitializerError e) {
            System.out.println("1st: " + e.getClass().getSimpleName());
        }
        // Second access should throw NoClassDefFoundError (class is erroneous)
        try {
            Object o = BadInit.obj;
            throw new RuntimeException("Should have thrown again");
        } catch (NoClassDefFoundError e) {
            System.out.println("2nd: " + e.getClass().getSimpleName());
        }
        System.out.println("OK");
    }
}
