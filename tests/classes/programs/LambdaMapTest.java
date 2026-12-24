import java.util.Map;
import java.util.HashMap;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Function;
import java.util.function.Supplier;

public class LambdaMapTest {
    public static void main(String[] args) {
        // Test: computeIfAbsent with lambda (like Log4j PluginCache)
        Map<String, String> map = new ConcurrentHashMap<>();
        String result = map.computeIfAbsent("key", k -> "value_" + k);
        if (!"value_key".equals(result)) throw new RuntimeException("Test1 failed: " + result);

        // Test: computeIfAbsent with method reference
        Map<String, Map<String, String>> registry = new HashMap<>();
        Map<String, String> inner = registry.computeIfAbsent("cat", k -> new ConcurrentHashMap<>());
        inner.put("a", "b");
        if (!"b".equals(registry.get("cat").get("a"))) throw new RuntimeException("Test2 failed");

        // Test: Supplier that creates objects (like Log4j's Lazy)
        Supplier<Map<String, String>> factory = ConcurrentHashMap::new;
        Map<String, String> m = factory.get();
        m.put("x", "y");
        if (!"y".equals(m.get("x"))) throw new RuntimeException("Test3 failed");

        System.out.println("OK");
    }
}
