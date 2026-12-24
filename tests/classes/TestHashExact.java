import java.util.*;
public class TestHashExact {
    static int test(int n) {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < n; i++) map.put("key_" + i, i);
        return map.size() == n ? 1 : -map.size();
    }
    public static int test53() { return test(53); }
    public static int test54() { return test(54); }
}
