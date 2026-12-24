import java.util.concurrent.ConcurrentHashMap;

public class IdentityKeyTest {
    // Key that uses identity hashCode (like AbstractClassLoaderValue$Sub)
    static class IdentityKey {
        final Object parent;
        final Object data;
        IdentityKey(Object parent, Object data) { this.parent = parent; this.data = data; }
        public int hashCode() { return 31 * System.identityHashCode(parent) + System.identityHashCode(data); }
        public boolean equals(Object o) {
            if (this == o) return true;
            if (!(o instanceof IdentityKey k)) return false;
            return parent == k.parent && data == k.data;
        }
    }

    public static void main(String[] args) {
        ConcurrentHashMap<IdentityKey, Object> map = new ConcurrentHashMap<>();
        Object parent = new Object();
        Object data = new Object();
        IdentityKey key = new IdentityKey(parent, data);

        // Verify hashCode consistency
        int h1 = key.hashCode();
        int h2 = key.hashCode();
        if (h1 != h2) throw new RuntimeException("hashCode inconsistent: " + h1 + " vs " + h2);

        // putIfAbsent
        Object memo = new Object();
        Object prev = map.putIfAbsent(key, memo);
        if (prev != null) throw new RuntimeException("putIfAbsent failed");

        // get with same key
        Object got = map.get(key);
        if (got != memo) throw new RuntimeException("get failed: " + got + " expected " + memo);

        // replace
        Object value = new Object();
        boolean rep = map.replace(key, memo, value);
        if (!rep) throw new RuntimeException("replace failed");

        // get after replace
        Object got2 = map.get(key);
        if (got2 != value) throw new RuntimeException("get after replace: " + got2);

        System.out.println("OK");
    }
}
