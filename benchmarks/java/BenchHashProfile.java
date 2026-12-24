import java.util.HashMap;

/**
 * Profiling benchmark to isolate HashMap overhead sources.
 * Separates: int-key put, int-key get, string-key put, string-key get
 */
public class BenchHashProfile {
    static HashMap<Integer, Integer> intMap;
    static HashMap<String, Integer> strMap;
    static Object[] objs;

    // Phase 1: Integer keys only (no string concat overhead)
    static long putInt() {
        HashMap<Integer, Integer> map = new HashMap<>();
        for (int i = 0; i < 50000; i++) map.put(i, i);
        intMap = map;
        return map.size();
    }
    static long getInt() {
        HashMap<Integer, Integer> map = intMap;
        int sum = 0;
        for (int i = 0; i < 50000; i++) {
            Integer v = map.get(i);
            if (v != null) sum += v;
        }
        return sum;
    }
    // Phase 2: String keys with concat (measures string alloc + hash overhead)
    static long putStr() {
        HashMap<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 50000; i++) map.put("key" + i, i);
        strMap = map;
        return map.size();
    }
    static long getStr() {
        HashMap<String, Integer> map = strMap;
        int sum = 0;
        for (int i = 0; i < 50000; i++) {
            Integer v = map.get("key" + i);
            if (v != null) sum += v;
        }
        return sum;
    }
    // Phase 3: pure object allocation
    static long alloc() {
        Object[] all = new Object[50000];
        for (int i = 0; i < 50000; i++) all[i] = new Object();
        objs = all;
        return all.length;
    }
    // Phase 4: invokeinterface tight loop (no alloc, just dispatch)
    static long iface() {
        Comparable<Integer> cmp = Integer.valueOf(0);
        int dummy = 0;
        for (int i = 0; i < 1000000; i++) dummy += cmp.compareTo(i);
        return dummy;
    }

    public static void main(String[] args) {
        Timing.time("put_int_50K", () -> putInt());
        Timing.time("get_int_50K", () -> { if (intMap == null) putInt(); }, () -> getInt());
        Timing.time("put_str_50K", () -> putStr());
        Timing.time("get_str_50K", () -> { if (strMap == null) putStr(); }, () -> getStr());
        Timing.time("alloc_50K", () -> alloc());
        Timing.time("iface_1M", () -> iface());
        System.out.println("DONE");
    }
}
