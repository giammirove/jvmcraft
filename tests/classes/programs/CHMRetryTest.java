import java.util.concurrent.ConcurrentHashMap;

public class CHMRetryTest {
    public static void main(String[] args) {
        ConcurrentHashMap<String, Object> map = new ConcurrentHashMap<>();
        String key = "test";
        
        // Simulate first iteration: putIfAbsent with memoizer1
        Object memo1 = new Object();
        Object prev1 = map.putIfAbsent(key, memo1);
        System.out.println("put1: prev=" + prev1); // should be null
        
        // Simulate: memoizer1.get() throws, so we try to remove
        boolean rem1 = map.remove(key, memo1);
        System.out.println("remove1: " + rem1); // should be true
        
        // Simulate second iteration: putIfAbsent with memoizer2
        Object memo2 = new Object();
        Object prev2 = map.putIfAbsent(key, memo2);
        System.out.println("put2: prev=" + prev2); // should be null (was removed)
        
        // If prev2 is NOT null, it means remove didn't work!
        if (prev2 != null) {
            System.out.println("BUG: remove didn't work, prev2=" + prev2 + " memo1=" + memo1);
            // Try to remove with the actual value in the map
            boolean rem2 = map.remove(key, prev2);
            System.out.println("remove with prev2: " + rem2);
        }
        
        System.out.println("OK");
    }
}
