// Regression guard for the IntegerCache (HotSpot semantics): valueOf in
// -128..127 returns the SAME instance (== true); outside the range returns
// distinct instances (== false, but .equals true). Cross-checked on HotSpot.
public class TestIntegerCache {
    // In-range identity: valueOf(100) == valueOf(100) must be true.
    static int inRangeIdentity() {
        Integer a = Integer.valueOf(100);
        Integer b = Integer.valueOf(100);
        return (a == b) ? 1 : 0;
    }
    // Boundary: -128 and 127 are cached, identity holds.
    static int boundaryIdentity() {
        return (Integer.valueOf(-128) == Integer.valueOf(-128)
             && Integer.valueOf(127)  == Integer.valueOf(127)) ? 1 : 0;
    }
    // Out-of-range: valueOf(1000) != valueOf(1000) (distinct objects),
    // but .equals is true and .intValue matches.
    static int outOfRangeDistinct() {
        Integer a = Integer.valueOf(1000);
        Integer b = Integer.valueOf(1000);
        boolean refNe = (a != b);
        boolean eq = a.equals(b);
        boolean valOk = (a.intValue() == 1000 && b.intValue() == 1000);
        return (refNe && eq && valOk) ? 1 : 0;
    }
    // Autoboxing (not explicit valueOf) also uses the cache: a HashMap with
    // small Integer keys round-trips correctly.
    static int autoboxRoundTrip() {
        java.util.HashMap<Integer,Integer> m = new java.util.HashMap<>();
        for (int i = 0; i < 200; i++) m.put(i, i * 2);
        int sum = 0;
        for (int i = 0; i < 200; i++) sum += m.get(i);
        return (sum == 200 * 199) ? 1 : 0; // 2*(0+1+..+199)
    }
    // Cached value is not corrupted across many valueOf calls of same value.
    static int stableAcrossCalls() {
        Integer first = Integer.valueOf(42);
        for (int i = 0; i < 1000; i++) {
            if (Integer.valueOf(42) != first) return 0;
            if (Integer.valueOf(42).intValue() != 42) return 0;
        }
        return 1;
    }
}
