import java.util.HashMap;

/**
 * Isolate the two costs hidden in BenchHashProfile's put_str/get_str:
 *   (A) the "key"+i StringBuilder concat per iteration
 *   (B) the actual map.put/get with a String key (hashCode + equals + buckets)
 * by measuring concat alone, and put/get with PRE-BUILT keys (no concat).
 */
public class BenchStrKey {
    static final int N = 200_000;
    // Pre-built keys (no concat in the timed loops)
    static String[] keys;
    static HashMap<String, Integer> map;

    static void buildKeys() {
        if (keys != null) return;
        keys = new String[N];
        for (int i = 0; i < N; i++) keys[i] = "key" + i;
    }
    // (A) concat-only cost
    static long concat() {
        int acc = 0;
        for (int i = 0; i < N; i++) {
            String s = "key" + i;
            acc += s.length();
        }
        return acc;
    }
    // (B) put with pre-built keys (equals + bucket logic)
    static long put(String[] keys) {
        HashMap<String, Integer> m = new HashMap<>();
        for (int i = 0; i < N; i++) m.put(keys[i], i);
        map = m;
        return m.size();
    }
    // (C) get with pre-built keys
    static long get(String[] keys, HashMap<String, Integer> m) {
        long sum = 0;
        for (int i = 0; i < N; i++) { Integer v = m.get(keys[i]); if (v != null) sum += v; }
        return sum;
    }
    // (D) String.hashCode in isolation, which the strings remember
    static long hash(String[] keys) {
        int h = 0;
        for (int i = 0; i < N; i++) h ^= keys[i].hashCode();
        return h;
    }

    public static void main(String[] args) {
        Timing.time("concat_only", () -> concat());
        Timing.time("put_prebuilt", () -> buildKeys(), () -> put(keys));
        Timing.time("get_prebuilt", () -> { buildKeys(); if (map == null) put(keys); }, () -> get(keys, map));
        Timing.time("hashCode_only", () -> buildKeys(), () -> hash(keys));
        System.out.println("DONE");
    }
}
