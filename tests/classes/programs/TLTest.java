public class TLTest {
    static ThreadLocal<String> tl = ThreadLocal.withInitial(() -> "hello");
    public static void main(String[] args) {
        System.out.println("value: " + tl.get());
    }
}
