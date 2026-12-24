import java.util.concurrent.ConcurrentHashMap;

public class ConcurrentHashMapTest {
    public static void main(String[] args) {
        ConcurrentHashMap<String, String> map = new ConcurrentHashMap<>();
        
        // Test put and get
        map.put("a", "1");
        map.put("b", "2");
        if (!"1".equals(map.get("a"))) throw new RuntimeException("put/get failed");
        
        // Test remove (uses replaceNode internally)
        map.remove("a");
        if (map.get("a") != null) throw new RuntimeException("remove failed");
        
        // Test putIfAbsent
        map.putIfAbsent("c", "3");
        map.putIfAbsent("c", "4"); // should not replace
        if (!"3".equals(map.get("c"))) throw new RuntimeException("putIfAbsent failed");
        
        // Test computeIfAbsent (uses putVal)
        String v = map.computeIfAbsent("d", k -> "computed_" + k);
        if (!"computed_d".equals(v)) throw new RuntimeException("computeIfAbsent failed: " + v);
        
        System.out.println("OK");
    }
}
