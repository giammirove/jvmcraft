import java.util.*;
public class TestHashTreeify {
    // Use keys that are guaranteed to have same hash bucket (force collision)
    // In JDK HashMap, bucket index = hash & (capacity-1)
    // Let's use Integer keys which have hash = value itself
    // With capacity 128, keys with same (hash & 127) go to same bucket
    public static int testNoTreeify() {
        // Use capacity hint to avoid resize, test pure put/get
        Map<String, Integer> map = new HashMap<>(256);
        for (int i = 0; i < 100; i++) map.put("key_" + i, i);
        return map.size() == 100 ? 1 : -map.size();
    }
    // Same test but with default capacity (forces resize)
    public static int testWithResize() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 55; i++) map.put("key_" + i, i);
        int sz = map.size();
        if (sz != 55) return -(sz);
        // Also verify get works
        int found = 0;
        for (int i = 0; i < 55; i++) {
            if (map.get("key_" + i) != null) found++;
        }
        return found == 55 ? 1 : -(1000 + (55 - found));
    }
}
