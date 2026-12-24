/**
 * Benchmark suite for comparing JVMCraft vs HotSpot -Xint (interpreter mode).
 * Each test prints elapsed time in ms. Run on real JVM with: java -Xint Benchmark
 */
public class Benchmark {

    // =========================================================================
    // 1. PURE ARITHMETIC (no heap access) — best case for JIT
    // =========================================================================

    static long benchArithmeticSum() {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            sum += i;
        }
        return sum;
    }

    static long benchFibonacci() {
        long a = 0, b = 1;
        for (int i = 0; i < 1_000_000; i++) {
            long temp = a + b;
            a = b;
            b = temp;
        }
        return b;
    }

    static int benchBitManip() {
        int val = 0xDEADBEEF;
        for (int i = 0; i < 5_000_000; i++) {
            val ^= (i * 2654435761L) >>> 16;
            val = (val << 1) | (val >>> 31);
        }
        return val;
    }

    // =========================================================================
    // 2. ARRAY ACCESS — tests array load/store in loops
    // =========================================================================

    static long benchArraySum() {
        int[] arr = new int[1000];
        for (int i = 0; i < arr.length; i++) arr[i] = i;
        long sum = 0;
        for (int iter = 0; iter < 10_000; iter++) {
            for (int i = 0; i < arr.length; i++) {
                sum += arr[i];
            }
        }
        return sum;
    }

    static int benchArraySort() {
        int[] arr = new int[10_000];
        // Fill with pseudo-random values
        int seed = 12345;
        for (int i = 0; i < arr.length; i++) {
            seed = seed * 1103515245 + 12345;
            arr[i] = seed;
        }
        // Bubble sort (intentionally O(n^2) to stress invoke + array access)
        for (int i = 0; i < arr.length - 1; i++) {
            for (int j = 0; j < arr.length - 1 - i; j++) {
                if (arr[j] > arr[j + 1]) {
                    int tmp = arr[j];
                    arr[j] = arr[j + 1];
                    arr[j + 1] = tmp;
                }
            }
        }
        return arr[0];
    }

    static long benchByteArrayHash() {
        byte[] data = new byte[1024];
        for (int i = 0; i < data.length; i++) data[i] = (byte)(i * 31);
        long hash = 0;
        for (int iter = 0; iter < 50_000; iter++) {
            hash = 0;
            for (int i = 0; i < data.length; i++) {
                hash = hash * 31 + data[i];
            }
        }
        return hash;
    }

    // =========================================================================
    // 3. METHOD CALLS — tests invokevirtual dispatch overhead
    // =========================================================================

    interface Counter { int next(int current); }
    static class AddCounter implements Counter {
        public int next(int current) { return current + 1; }
    }
    static class MulCounter implements Counter {
        public int next(int current) { return current * 2 + 1; }
    }

    static int benchVirtualDispatch() {
        Counter c = new AddCounter();
        int val = 0;
        for (int i = 0; i < 5_000_000; i++) {
            val = c.next(val);
        }
        return val;
    }

    static int benchPolymorphicDispatch() {
        Counter[] counters = { new AddCounter(), new MulCounter() };
        int val = 0;
        for (int i = 0; i < 2_000_000; i++) {
            val = counters[i & 1].next(val);
            val &= 0x7FFFFFFF;
        }
        return val;
    }

    // =========================================================================
    // 4. OBJECT ALLOCATION + FIELD ACCESS — tests heap pressure
    // =========================================================================

    static class Node {
        int value;
        Node next;
        Node(int v, Node n) { value = v; next = n; }
    }

    static int benchLinkedList() {
        // Build a linked list of 10000 nodes, traverse it 100 times
        Node head = null;
        for (int i = 0; i < 10_000; i++) {
            head = new Node(i, head);
        }
        int sum = 0;
        for (int iter = 0; iter < 100; iter++) {
            Node n = head;
            while (n != null) {
                sum += n.value;
                n = n.next;
            }
        }
        return sum;
    }

    static int benchFieldAccess() {
        Node node = new Node(0, null);
        for (int i = 0; i < 5_000_000; i++) {
            node.value = node.value + 1;
        }
        return node.value;
    }

    // =========================================================================
    // 5. STRING OPERATIONS — tests real-world JDK code paths
    // =========================================================================

    static int benchStringConcat() {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 100_000; i++) {
            sb.append('x');
        }
        return sb.length();
    }

    static int benchStringSearch() {
        String haystack = "a".repeat(10000) + "needle" + "b".repeat(10000);
        int found = 0;
        for (int i = 0; i < 1000; i++) {
            if (haystack.indexOf("needle") >= 0) found++;
        }
        return found;
    }

    // =========================================================================
    // RUNNER
    // =========================================================================

    static long time(Runnable r) {
        long start = System.nanoTime();
        r.run();
        return (System.nanoTime() - start) / 1_000_000;
    }

    public static void main(String[] args) {
        // Warmup (ensure classes loaded)
        benchArithmeticSum();
        benchFibonacci();

        System.out.println("=== JVM Interpreter Benchmark ===");
        System.out.println();

        long t;

        // 1. Pure arithmetic
        t = time(() -> benchArithmeticSum());
        System.out.println("arithmetic_sum_10M:    " + t + " ms");

        t = time(() -> benchFibonacci());
        System.out.println("fibonacci_1M:          " + t + " ms");

        t = time(() -> benchBitManip());
        System.out.println("bit_manip_5M:          " + t + " ms");

        // 2. Array access
        t = time(() -> benchArraySum());
        System.out.println("array_sum_10Mx1K:      " + t + " ms");

        t = time(() -> benchArraySort());
        System.out.println("bubble_sort_10K:       " + t + " ms");

        t = time(() -> benchByteArrayHash());
        System.out.println("byte_hash_50Kx1K:      " + t + " ms");

        // 3. Method calls
        t = time(() -> benchVirtualDispatch());
        System.out.println("virtual_dispatch_5M:   " + t + " ms");

        t = time(() -> benchPolymorphicDispatch());
        System.out.println("polymorphic_2M:        " + t + " ms");

        // 4. Object/field access
        t = time(() -> benchLinkedList());
        System.out.println("linked_list_10Kx100:   " + t + " ms");

        t = time(() -> benchFieldAccess());
        System.out.println("field_access_5M:       " + t + " ms");

        // 5. String ops
        t = time(() -> benchStringConcat());
        System.out.println("string_concat_100K:    " + t + " ms");

        t = time(() -> benchStringSearch());
        System.out.println("string_search_1K:      " + t + " ms");

        System.out.println();
        System.out.println("DONE");
    }
}
