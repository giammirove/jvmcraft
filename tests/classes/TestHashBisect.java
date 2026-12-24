import java.util.*;
public class TestHashBisect {
    static int test(int n) {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < n; i++) map.put("key_" + i, i);
        return map.size() == n ? 1 : -map.size();
    }
    public static int test50() { return test(50); }
    public static int test52() { return test(52); }
    public static int test55() { return test(55); }
    public static int test57() { return test(57); }
    public static int test58() { return test(58); }
    public static int test59() { return test(59); }
    public static int test60() { return test(60); }
}
