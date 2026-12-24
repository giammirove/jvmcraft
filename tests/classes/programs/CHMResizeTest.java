import java.util.concurrent.ConcurrentHashMap;

public class CHMResizeTest {
    public static void main(String[] args) {
        // Force resize by adding many entries
        ConcurrentHashMap<Integer, String> map = new ConcurrentHashMap<>(2);
        for (int i = 0; i < 100; i++) {
            map.put(i, "val" + i);
        }
        if (map.size() != 100) throw new RuntimeException("size=" + map.size());
        // Test remove after resize
        map.remove(50);
        if (map.containsKey(50)) throw new RuntimeException("remove failed");
        if (map.size() != 99) throw new RuntimeException("size after remove=" + map.size());
        System.out.println("OK");
    }
}
