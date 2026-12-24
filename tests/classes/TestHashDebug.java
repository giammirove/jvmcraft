import java.util.*;

public class TestHashDebug {
    public static int testHash10() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 10; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < 10; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 45 ? 1 : -1;
    }
    public static int testHash20() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 20; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < 20; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 190 ? 1 : -1;
    }
    public static int testHash50() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 50; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < 50; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 1225 ? 1 : -1;
    }
    public static int testHash100() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 100; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < 100; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 4950 ? 1 : -1;
    }
}
