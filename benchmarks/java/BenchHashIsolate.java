import java.util.HashMap;

/**
 * Isolate where the put_str_50K time goes. Compare:
 *   A) just StringBuilder + toString (no map) — measures string concat
 *   B) just put with pre-built keys     — measures pure HashMap.put on String
 *   C) put with concat                  — original (A + B + map ops)
 */
public class BenchHashIsolate {
    public static void main(String[] args) {
        // A: pure string concat — no map
        long t0 = System.currentTimeMillis();
        String[] keys = new String[50000];
        for (int i = 0; i < 50000; i++) {
            keys[i] = "key" + i;
        }
        long t1 = System.currentTimeMillis();
        System.out.println("A_concat_only:   " + (t1 - t0) + " ms (last=" + keys[49999] + ")");

        // B: HashMap.put with pre-built keys — measures map work without alloc
        HashMap<String, Integer> map = new HashMap<>();
        t0 = System.currentTimeMillis();
        for (int i = 0; i < 50000; i++) {
            map.put(keys[i], i);
        }
        t1 = System.currentTimeMillis();
        System.out.println("B_put_prebuilt:  " + (t1 - t0) + " ms (size=" + map.size() + ")");

        // C: HashMap.get with pre-built keys
        int sum = 0;
        t0 = System.currentTimeMillis();
        for (int i = 0; i < 50000; i++) {
            Integer v = map.get(keys[i]);
            if (v != null) sum += v;
        }
        t1 = System.currentTimeMillis();
        System.out.println("C_get_prebuilt:  " + (t1 - t0) + " ms (sum=" + sum + ")");

        // D: just String.hashCode in a loop
        t0 = System.currentTimeMillis();
        long h = 0;
        for (int i = 0; i < 50000; i++) {
            h += keys[i].hashCode();
        }
        t1 = System.currentTimeMillis();
        System.out.println("D_hashcode_only: " + (t1 - t0) + " ms (h=" + h + ")");

        // E: just Integer.toString(int)
        t0 = System.currentTimeMillis();
        int ignore = 0;
        for (int i = 0; i < 50000; i++) {
            ignore ^= Integer.toString(i).length();
        }
        t1 = System.currentTimeMillis();
        System.out.println("E_int_tostring:  " + (t1 - t0) + " ms (i=" + ignore + ")");

        System.out.println("DONE");
    }
}
