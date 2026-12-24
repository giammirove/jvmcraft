import java.util.*;
public class TestHashTrace {
    // Minimal: put exactly 49 entries (just past the resize at 48)
    public static int test49() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 49; i++) map.put("key_" + i, i);
        return map.size() == 49 ? 1 : -map.size();
    }
    // Put 48 (should be at threshold, no resize yet)
    public static int test48() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 48; i++) map.put("key_" + i, i);
        return map.size() == 48 ? 1 : -map.size();
    }
    // Put 13 entries (triggers first resize from 16→32 at entry 12)
    public static int test13() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 13; i++) map.put("key_" + i, i);
        return map.size() == 13 ? 1 : -map.size();
    }
    // Put 25 entries (triggers resize from 32→64 at entry 24)
    public static int test25() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 25; i++) map.put("key_" + i, i);
        return map.size() == 25 ? 1 : -map.size();
    }
}
