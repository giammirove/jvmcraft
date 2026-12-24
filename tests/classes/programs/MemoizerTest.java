import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BiFunction;

public class MemoizerTest {
    static class Key {
        final String name;
        Key(String name) { this.name = name; }
        public int hashCode() { return name.hashCode(); }
        public boolean equals(Object o) { return o instanceof Key k && k.name.equals(name); }
    }

    static class Memoizer {
        final BiFunction<Object, Object, String> fn;
        String value;
        Memoizer(BiFunction<Object, Object, String> fn) { this.fn = fn; }
        String get() { if (value == null) value = fn.apply(null, null); return value; }
    }

    public static void main(String[] args) {
        ConcurrentHashMap<Key, Object> map = new ConcurrentHashMap<>();
        Key key = new Key("test");
        Memoizer memo = new Memoizer((a, b) -> "computed");

        // Simulate computeIfAbsent pattern
        Object existing = map.putIfAbsent(key, memo);
        if (existing != null) throw new RuntimeException("putIfAbsent should return null");

        String result = memo.get();
        if (!"computed".equals(result)) throw new RuntimeException("get failed: " + result);

        // Replace memoizer with result
        boolean replaced = map.replace(key, memo, result);
        if (!replaced) throw new RuntimeException("replace failed! map contains: " + map.get(key));

        // Verify
        Object got = map.get(key);
        if (!"computed".equals(got)) throw new RuntimeException("after replace: " + got);

        System.out.println("OK");
    }
}
