import java.util.*;
public class TestHashResize {
    // Test: put 60 keys, check size
    public static int testPutSize() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 60; i++) map.put("key_" + i, i);
        return map.size() == 60 ? 1 : -1;
    }
    // Test: put 60 keys, check containsKey for each
    public static int testContainsKey() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 60; i++) map.put("key_" + i, i);
        int found = 0;
        for (int i = 0; i < 60; i++) {
            if (map.containsKey("key_" + i)) found++;
        }
        return found == 60 ? 1 : -(60 - found);
    }
    // Test: put 60 keys, get each - how many return correct value?
    public static int testGetCorrect() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 60; i++) map.put("key_" + i, i);
        int correct = 0;
        for (int i = 0; i < 60; i++) {
            Integer v = map.get("key_" + i);
            if (v != null && v == i) correct++;
        }
        return correct == 60 ? 1 : -(60 - correct);
    }
}
