import java.util.Map;
import java.util.HashMap;
import java.util.concurrent.ConcurrentHashMap;

public class ComputeIfAbsentTest {
    public static void main(String[] args) {
        // Simulate what PluginCache.loadCacheFiles does
        Map<String, Map<String, String>> categories = new HashMap<>();

        // getCategory equivalent
        Map<String, String> converterMap = categories.computeIfAbsent("converter", k -> new ConcurrentHashMap<>());

        // Store entries (like loadCacheFiles does)
        String key = "d";
        String className = "org.apache.logging.log4j.core.pattern.DatePatternConverter";
        converterMap.computeIfAbsent(key, k -> className);

        // Verify
        Map<String, String> retrieved = categories.get("converter");
        if (retrieved == null) throw new RuntimeException("category not found");
        String val = retrieved.get("d");
        if (val == null) throw new RuntimeException("key 'd' not found in converter map");
        if (!className.equals(val)) throw new RuntimeException("wrong value: " + val);

        System.out.println("OK");
    }
}
