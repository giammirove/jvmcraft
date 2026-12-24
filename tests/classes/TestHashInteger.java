import java.util.*;
public class TestHashInteger {
    public static int testIntKeys100() {
        Map<Integer, Integer> map = new HashMap<>();
        for (int i = 0; i < 100; i++) map.put(i, i);
        return map.size() == 100 ? 1 : -map.size();
    }
    public static int testStringKeys100PreSized() {
        Map<String, Integer> map = new HashMap<>(256);
        for (int i = 0; i < 100; i++) map.put("k" + i, i);
        return map.size() == 100 ? 1 : -map.size();
    }
}
