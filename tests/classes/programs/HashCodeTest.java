import java.util.concurrent.ConcurrentHashMap;

public class HashCodeTest {
    public static void main(String[] args) {
        Object key = new Object();
        int h1 = key.hashCode();
        int h2 = key.hashCode();
        if (h1 != h2) throw new RuntimeException("hashCode inconsistent: " + h1 + " vs " + h2);

        // Test: put with key, then replace with same key
        ConcurrentHashMap<Object, String> map = new ConcurrentHashMap<>();
        map.put(key, "old");
        boolean replaced = map.replace(key, "old", "new");
        if (!replaced) throw new RuntimeException("replace failed!");
        if (!"new".equals(map.get(key))) throw new RuntimeException("get after replace: " + map.get(key));

        // Test: putIfAbsent then replace (like AbstractClassLoaderValue)
        Object key2 = new Object();
        Object memoizer = new Object();
        Object value = new Object();
        map.putIfAbsent(key2, "memo");
        boolean rep = map.replace(key2, "memo", "value");
        if (!rep) throw new RuntimeException("replace after putIfAbsent failed!");

        System.out.println("OK");
    }
}
