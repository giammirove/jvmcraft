import java.util.*;
public class TestHashNarrow {
    static int test(int n) {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < n; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < n; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        int expected = n * (n - 1) / 2;
        return sum == expected ? 1 : -1;
    }
    public static int test60() { return test(60); }
    public static int test70() { return test(70); }
    public static int test80() { return test(80); }
    public static int test90() { return test(90); }
}
