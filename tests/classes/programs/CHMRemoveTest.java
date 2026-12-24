import java.util.concurrent.ConcurrentHashMap;

public class CHMRemoveTest {
    public static void main(String[] args) {
        ConcurrentHashMap<Object, Object> map = new ConcurrentHashMap<>();
        Object key = new Object();
        Object val = new Object();
        
        // putIfAbsent then remove with value - exactly what computeIfAbsent does
        Object prev = map.putIfAbsent(key, val);
        if (prev != null) throw new RuntimeException("putIfAbsent should return null, got " + prev);
        
        // Verify it's there
        Object got = map.get(key);
        if (got != val) throw new RuntimeException("get should return val, got " + got);
        
        // remove(key, val) - should succeed since val == val (same reference)
        boolean removed = map.remove(key, val);
        if (!removed) throw new RuntimeException("remove(key, val) failed!");
        
        // Verify removed
        if (map.get(key) != null) throw new RuntimeException("should be null after remove");
        
        System.out.println("OK");
    }
}
