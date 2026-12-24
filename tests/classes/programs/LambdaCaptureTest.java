import java.util.function.Function;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public class LambdaCaptureTest {
    public static void main(String[] args) {
        // Test: lambda capturing String, String, boolean, boolean, String
        String className = "MyClass";
        String name = "myName";
        boolean printable = true;
        boolean defer = false;
        String category = "converter";

        Function<String, String> f = key -> className + ":" + name + ":" + printable + ":" + defer + ":" + category + ":" + key;
        String result = f.apply("test");
        String expected = "MyClass:myName:true:false:converter:test";
        if (!expected.equals(result)) {
            throw new RuntimeException("Failed: " + result);
        }

        // Test: computeIfAbsent with capturing lambda
        Map<String, String> map = new ConcurrentHashMap<>();
        map.computeIfAbsent("key1", k -> className + "_" + k);
        if (!"MyClass_key1".equals(map.get("key1"))) {
            throw new RuntimeException("computeIfAbsent failed: " + map.get("key1"));
        }

        System.out.println("OK");
    }
}
