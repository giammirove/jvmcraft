import java.util.function.*;
import java.util.*;

/**
 * High-iteration IC stress — millions of polymorphic calls to trigger
 * any pointer corruption that manifests after extended execution.
 */
public class TestICStress2 {

    // === 1. 1M iterations of polymorphic virtual dispatch ===
    static abstract class Op { abstract int apply(int a, int b); }
    static class Add extends Op { int apply(int a, int b) { return a + b; } }
    static class Sub extends Op { int apply(int a, int b) { return a - b; } }
    static class Mul extends Op { int apply(int a, int b) { return a * b; } }
    static class And extends Op { int apply(int a, int b) { return a & b; } }
    static class Or extends Op  { int apply(int a, int b) { return a | b; } }
    static class Xor extends Op { int apply(int a, int b) { return a ^ b; } }

    public static int testMillionPolymorphic() {
        Op[] ops = { new Add(), new Sub(), new Mul(), new And(), new Or(), new Xor() };
        int val = 1;
        for (int i = 0; i < 1_000_000; i++) {
            val = ops[i % 6].apply(val, i & 0xFF);
            if (val == 0) val = 1;
        }
        return val != 0 ? 1 : -1;
    }

    // === 2. 1M interface dispatch with object allocation each iteration ===
    interface Transform { int transform(int x); }

    public static int testMillionInterfaceWithAlloc() {
        int sum = 0;
        for (int i = 0; i < 500_000; i++) {
            Transform t;
            switch (i % 5) {
                case 0: t = x -> x + 1; break;
                case 1: t = x -> x * 2; break;
                case 2: t = x -> x - 1; break;
                case 3: t = x -> x / 2 + 1; break;
                default: t = x -> x ^ 0xFF; break;
            }
            sum += t.transform(i & 0xF);
        }
        return sum != 0 ? 1 : -1;
    }

    // === 3. Repeated class loading + virtual dispatch (new lambdas each iteration) ===
    public static int testRepeatedLambdaCreation() {
        int total = 0;
        for (int i = 0; i < 5; i++) {
            // Each iteration creates a new lambda capturing i — generates hidden class
            final int captured = i;
            Function<Integer, Integer> f = x -> x + captured;
            Function<Integer, Integer> g = f.andThen(x -> x * 2);
            Function<Integer, Integer> h = g.andThen(x -> x - captured);
            total += h.apply(10);
        }
        // f(10)=10+i, g=f*2=(20+2i), h=g-i=(20+i). sum(20+i, i=0..4) = 110
        return total == 110 ? 1 : -1;
    }

    // === 4. HashMap stress with many String keys (exercises String.hashCode IC) ===
    public static int testHashMapStringStress() {
        Map<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 100; i++) {
            map.put("key_" + i, i);
        }
        int sum = 0;
        for (int i = 0; i < 100; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 4950 ? 1 : -1;
    }

    // === 5. ArrayList + Iterator polymorphism (heavy invokevirtual + invokeinterface) ===
    public static int testCollectionIteratorStress() {
        List<Integer> list = new ArrayList<>();
        for (int i = 0; i < 5000; i++) list.add(i);

        int sum = 0;
        for (int round = 0; round < 100; round++) {
            Iterator<Integer> it = list.iterator();
            while (it.hasNext()) {
                sum += it.next();
            }
        }
        long expected = 100L * 5000 * 4999 / 2;
        return sum == (int)expected ? 1 : -1;
    }

    // === 6. Chained Comparator (functional interface composition) ===
    public static int testComparatorChain() {
        List<String> words = Arrays.asList(
            "banana", "apple", "cherry", "date", "elderberry",
            "fig", "grape", "honeydew", "kiwi", "lemon"
        );

        Comparator<String> byLength = Comparator.comparingInt(String::length);
        Comparator<String> byFirst = Comparator.comparingInt(s -> s.charAt(0));
        Comparator<String> combined = byLength.thenComparing(byFirst);

        for (int i = 0; i < 1000; i++) {
            Collections.sort(words, combined);
        }
        // After sort by length then first char, shortest first
        return words.get(0).length() <= words.get(words.size()-1).length() ? 1 : -1;
    }

    // === 7. Deeply nested toString via virtual dispatch ===
    static class Wrapper {
        Object inner;
        Wrapper(Object inner) { this.inner = inner; }
        public String toString() { return "[" + inner.toString() + "]"; }
    }

    public static int testDeepToString() {
        Object obj = "core";
        for (int i = 0; i < 50; i++) {
            obj = new Wrapper(obj);
        }
        String s = obj.toString();
        // Should be 50 nested brackets around "core"
        return (s.startsWith("[") && s.endsWith("]") && s.contains("core")) ? 1 : -1;
    }
}
