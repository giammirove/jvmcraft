import java.util.function.Supplier;
import java.util.function.Function;
import java.util.function.BiFunction;

public class LambdaGenTest {
    public static String hello() { return "hello"; }
    public static String transform(String s) { return s.toUpperCase(); }
    public static String combine(String a, String b) { return a + b; }

    public static void main(String[] args) {
        // Test 1: Supplier lambda (no args)
        Supplier<String> s = LambdaGenTest::hello;
        String r1 = s.get();
        if (!"hello".equals(r1)) throw new RuntimeException("Test1 failed: " + r1);

        // Test 2: Function lambda (1 arg)
        Function<String, String> f = LambdaGenTest::transform;
        String r2 = f.apply("world");
        if (!"WORLD".equals(r2)) throw new RuntimeException("Test2 failed: " + r2);

        // Test 3: BiFunction lambda (2 args)
        BiFunction<String, String, String> bf = LambdaGenTest::combine;
        String r3 = bf.apply("a", "b");
        if (!"ab".equals(r3)) throw new RuntimeException("Test3 failed: " + r3);

        // Test 4: Lambda with capture
        String prefix = "pre_";
        Function<String, String> cap = x -> prefix + x;
        String r4 = cap.apply("test");
        if (!"pre_test".equals(r4)) throw new RuntimeException("Test4 failed: " + r4);

        System.out.println("OK");
    }
}
