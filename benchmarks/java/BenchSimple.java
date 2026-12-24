/**
 * Simple benchmark — no lambdas, no streams, just loops and System.currentTimeMillis().
 * Run on real JVM: java -Xint BenchSimple
 * Run on JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchSimple
 */
public class BenchSimple {

    // 1. Pure arithmetic sum
    static long benchSum() {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            sum += i;
        }
        return sum;
    }

    // 2. Fibonacci
    static long benchFib() {
        long a = 0, b = 1;
        for (int i = 0; i < 1_000_000; i++) {
            long t = a + b;
            a = b;
            b = t;
        }
        return b;
    }

    // 3. Array fill + sum
    static long benchArray() {
        int[] arr = new int[1000];
        for (int i = 0; i < arr.length; i++) arr[i] = i * 3;
        long sum = 0;
        for (int iter = 0; iter < 10_000; iter++) {
            for (int i = 0; i < arr.length; i++) {
                sum += arr[i];
            }
        }
        return sum;
    }

    // 4. Bubble sort (invoke + array + branch heavy)
    static int benchSort() {
        int[] arr = new int[5000];
        int seed = 7;
        for (int i = 0; i < arr.length; i++) {
            seed = seed * 1103515245 + 12345;
            arr[i] = seed & 0x7FFFFFFF;
        }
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

    // 5. Virtual dispatch
    interface Adder { int add(int a, int b); }
    static class IntAdder implements Adder {
        public int add(int a, int b) { return a + b; }
    }

    static int benchVirtual() {
        Adder adder = new IntAdder();
        int val = 0;
        for (int i = 0; i < 5_000_000; i++) {
            val = adder.add(val, 1);
        }
        return val;
    }

    // 6. int[1] "box" loop (array load/store) — NOT instance-field access.
    //    See BenchField.java (field_20M) for real getfield/putfield coverage.
    static int benchArrayBox() {
        int[] box = new int[1]; // simulate field with array slot
        for (int i = 0; i < 5_000_000; i++) {
            box[0] = box[0] + 1;
        }
        return box[0];
    }

    // 7. String hash (byte array iteration like StringLatin1.hashCode)
    static int benchStringHash() {
        byte[] str = new byte[256];
        for (int i = 0; i < str.length; i++) str[i] = (byte)(i + 32);
        int hash = 0;
        for (int iter = 0; iter < 100_000; iter++) {
            hash = 0;
            for (int i = 0; i < str.length; i++) {
                hash = hash * 31 + str[i];
            }
        }
        return hash;
    }

    // 8. Pure array allocation (new byte[8] throughput — exec_new/alloc_array path)
    static long benchAlloc8() {
        long acc = 0;
        for (int i = 0; i < 10_000_000; i++) {
            byte[] b = new byte[8];
            b[0] = (byte) i;
            acc += b[0];
        }
        return acc;
    }

    public static void main(String[] args) {
        System.out.println("=== Benchmark (interpreter) ===");
        Timing.time("sum_10M", () -> benchSum());
        Timing.time("fib_1M", () -> benchFib());
        Timing.time("array_10Mx1K", () -> benchArray());
        Timing.time("sort_5K", () -> benchSort());
        Timing.time("virtual_5M", () -> benchVirtual());

        // NOTE: this is an int[1] box loop (array load/store), NOT instance-field
        // access — see BenchField (field_20M) for real getfield/putfield coverage.
        Timing.time("arraybox_5M", () -> benchArrayBox());
        Timing.time("str_hash_100K", () -> benchStringHash());
        Timing.time("alloc_byte8_10M", () -> benchAlloc8());

        System.out.println("DONE");
    }
}
