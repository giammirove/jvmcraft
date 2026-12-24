import java.lang.invoke.*;

/**
 * Tests that long values (representing native pointers) survive MH dispatch intact.
 * Derived from JNA's usage pattern: malloc returns a long pointer, stored in fields,
 * passed through MethodHandle chains, then used in free/getInt/setInt.
 * Uses values in macOS heap range (0x6000_xxxx_xxxx) to catch corruption.
 */
public class TestLongCorruption {

    // --- Test 1: long through invokedynamic StringConcat ---
    // The concat LambdaForm uses mix(J,I)J which passes longs through linkToStatic.
    public static int testLongConcat() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            long addr = 0x600001230000L + i * 8;
            String s = "ptr=" + addr;
            // Parse it back
            String numStr = s.substring(4);
            long parsed = Long.parseLong(numStr);
            if (parsed != addr) failures++;
        }
        return failures;
    }

    // --- Test 2: long through static MethodHandle.invokeExact ---
    static long identityLong(long v) { return v; }

    public static int testLongStaticMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findStatic(TestLongCorruption.class, "identityLong",
                MethodType.methodType(long.class, long.class));
            for (int i = 0; i < 200; i++) {
                long addr = 0x600001230000L + i * 8;
                long result = (long) mh.invokeExact(addr);
                if (result != addr) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 3: long through bound MH (insertArguments with long) ---
    static long addLongs(long a, long b) { return a + b; }

    public static int testLongBoundMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle base = L.findStatic(TestLongCorruption.class, "addLongs",
                MethodType.methodType(long.class, long.class, long.class));
            for (int i = 0; i < 200; i++) {
                long addr = 0x600001230000L + i * 8;
                MethodHandle bound = MethodHandles.insertArguments(base, 0, addr);
                long result = (long) bound.invokeExact(100L);
                if (result != addr + 100L) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 4: long stored in field, read back via MH getter ---
    long peerField;

    public static int testLongFieldMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle setter = L.findSetter(TestLongCorruption.class, "peerField", long.class);
            MethodHandle getter = L.findGetter(TestLongCorruption.class, "peerField", long.class);
            TestLongCorruption obj = new TestLongCorruption();
            for (int i = 0; i < 200; i++) {
                long addr = 0x600001230000L + i * 8;
                setter.invokeExact(obj, addr);
                long result = (long) getter.invokeExact(obj);
                if (result != addr) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 5: long through virtual dispatch ---
    static abstract class Peer {
        abstract long getAddress();
    }
    static class Heap extends Peer {
        long addr;
        Heap(long a) { this.addr = a; }
        long getAddress() { return addr; }
    }

    public static int testLongVirtualMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findVirtual(Peer.class, "getAddress",
                MethodType.methodType(long.class));
            for (int i = 0; i < 200; i++) {
                long addr = 0x600001230000L + i * 8;
                Peer p = new Heap(addr);
                long result = (long) mh.invoke(p);
                if (result != addr) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 6: long mixed with int args (interleaved cat-2/cat-1) ---
    static long mixedArgs(long a, int b, long c, int d) { return a + b + c + d; }

    public static int testLongMixedArgs() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle mh = L.findStatic(TestLongCorruption.class, "mixedArgs",
                MethodType.methodType(long.class, long.class, int.class, long.class, int.class));
            for (int i = 0; i < 200; i++) {
                long a = 0x600001230000L + i;
                long c = 0x700002340000L + i;
                long result = (long) mh.invokeExact(a, i, c, i);
                long expected = a + i + c + i;
                if (result != expected) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 7: long through filterReturnValue chain ---
    static long shiftLeft(long v) { return v << 1; }

    public static int testLongFilterReturn() {
        int failures = 0;
        try {
            MethodHandles.Lookup L = MethodHandles.lookup();
            MethodHandle id = L.findStatic(TestLongCorruption.class, "identityLong",
                MethodType.methodType(long.class, long.class));
            MethodHandle shift = L.findStatic(TestLongCorruption.class, "shiftLeft",
                MethodType.methodType(long.class, long.class));
            MethodHandle chain = MethodHandles.filterReturnValue(id, shift);
            for (int i = 0; i < 200; i++) {
                long addr = 0x100001230000L + i;
                long result = (long) chain.invokeExact(addr);
                if (result != (addr << 1)) failures++;
            }
        } catch (Throwable t) { return -1; }
        return failures;
    }

    // --- Test 8: repeated malloc/free simulation (store long in array, retrieve) ---
    public static int testLongArrayStore() {
        int failures = 0;
        long[] ptrs = new long[200];
        for (int i = 0; i < 200; i++) {
            ptrs[i] = 0x600001230000L + i * 16;
        }
        // Simulate pointer usage pattern: store, do work, retrieve
        for (int round = 0; round < 10; round++) {
            for (int i = 0; i < 200; i++) {
                long expected = 0x600001230000L + i * 16;
                if (ptrs[i] != expected) failures++;
                // "Use" the pointer
                String s = "k" + i;
                if (s.length() < 2) failures += 1000;
            }
        }
        return failures;
    }

    // --- Test 9: long through HashMap (the JNA Function cache pattern) ---
    public static int testLongHashMap() {
        int failures = 0;
        java.util.HashMap<String, Long> map = new java.util.HashMap<>();
        for (int i = 0; i < 200; i++) {
            long addr = 0x600001230000L + i * 8;
            map.put("fn" + i, addr);
        }
        for (int i = 0; i < 200; i++) {
            long expected = 0x600001230000L + i * 8;
            Long val = map.get("fn" + i);
            if (val == null || val != expected) failures++;
        }
        return failures;
    }

    // --- Test 10: long survives exception handling path ---
    static long mayThrow(long v, boolean doThrow) throws Exception {
        if (doThrow) throw new Exception("test");
        return v;
    }

    public static int testLongException() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            long addr = 0x600001230000L + i * 8;
            try {
                long r = mayThrow(addr, false);
                if (r != addr) failures++;
            } catch (Exception e) { failures += 1000; }
            try {
                mayThrow(addr, true);
                failures += 1000;
            } catch (Exception e) {
                // expected
            }
        }
        return failures;
    }
}
