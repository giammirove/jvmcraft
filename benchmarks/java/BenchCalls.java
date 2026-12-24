import java.util.Objects;
import java.util.function.IntBinaryOperator;
import java.util.function.IntSupplier;

/**
 * Call-path and bytecode-path coverage: each test isolates one interpreter
 * path (constructor invokespecial + new + aastore, invokedynamic lambdas and
 * string concat, static natives, static intrinsics, table/lookupswitch).
 *   HotSpot: java -Xint BenchCalls
 *   JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchCalls
 * Every result is deterministic (no identity hashes or times in r=...).
 */
public class BenchCalls {
    static final class Vec3 {
        final int x, y, z;
        Vec3(int x, int y, int z) { this.x = x; this.y = y; this.z = z; }   // invokespecial Object.<init>
    }
    static class Base { int v; Base(int v) { this.v = v; } }
    static final class Derived extends Base {
        Derived(int v) { super(v + 1); }                                     // invokespecial super.<init>
        private int twice() { return v * 2; }                                // private: invokevirtual/special
        int call() { return twice(); }
    }

    // new + invokespecial <init> chains + aastore into an Object[] (subtype check)
    static long ctor(int iters) {
        Object[] ring = new Object[64];
        long acc = 0;
        for (int i = 0; i < iters; i++) {
            Vec3 v = new Vec3(i, i + 1, i + 2);
            Derived d = new Derived(i);
            ring[i & 63] = v;
            ring[(i + 1) & 63] = d;
            acc += v.x + v.z + d.call();
        }
        return acc;
    }

    // invokedynamic: non-capturing and capturing lambdas, called through the interface
    static long lambda(int iters) {
        IntBinaryOperator add = (a, b) -> a + b;
        long acc = 0;
        for (int i = 0; i < iters; i++) {
            final int k = i;
            IntSupplier s = () -> k * 3;           // capturing: a new instance per iteration
            acc += add.applyAsInt(i, 1) + s.getAsInt();
        }
        return acc;
    }

    // invokedynamic makeConcatWithConstants
    static long concat(int iters) {
        long acc = 0;
        for (int i = 0; i < iters; i++) {
            String s = "k" + i + ":" + (i & 7);
            acc += s.length();
        }
        return acc;
    }

    // static natives on the invokestatic path
    static long staticNative(int iters) {
        int[] src = new int[16], dst = new int[16];
        for (int i = 0; i < 16; i++) src[i] = i;
        long acc = 0;
        for (int i = 0; i < iters; i++) {
            System.arraycopy(src, i & 7, dst, 0, 8);
            if (Thread.currentThread() != null) acc += dst[i & 7];
        }
        return acc;
    }

    // static intrinsics: Math, Integer/Long, Double bits, Objects
    static long intrinsics(int iters) {
        long acc = 0;
        double d = 0;
        Object o = "x";
        for (int i = 0; i < iters; i++) {
            acc += Math.max(i, 7) - Math.min(i, 3) + Math.abs(i - 500);
            acc += Integer.bitCount(i) + Long.numberOfTrailingZeros(i | 0x100L);
            d += Math.sqrt(i & 1023) + Math.floor(i * 0.5);
            acc += Double.doubleToRawLongBits(d) & 1;
            acc += Objects.requireNonNull(o).hashCode() & 1;
        }
        return acc + (long) d;
    }

    // tableswitch (dense) and lookupswitch (sparse)
    static long switches(int iters) {
        long acc = 0;
        for (int i = 0; i < iters; i++) {
            switch (i & 7) {
                case 0: acc += 1; break;
                case 1: acc += 3; break;
                case 2: acc -= 2; break;
                case 3: acc += 7; break;
                case 4: acc ^= 5; break;
                case 5: acc += 11; break;
                case 6: acc -= 1; break;
                default: acc += 2;
            }
            switch ((i * 31) & 0x3ff) {
                case 1: acc += 1; break;
                case 100: acc += 2; break;
                case 333: acc += 3; break;
                case 512: acc += 4; break;
                case 1000: acc += 5; break;
                default: acc += 0;
            }
        }
        return acc;
    }

    public static void main(String[] args) {
        Timing.time("ctor_6M", () -> ctor(6_000_000));
        Timing.time("lambda_5M", () -> lambda(5_000_000));
        Timing.time("concat_1M", () -> concat(1_000_000));
        Timing.time("static_native_10M", () -> staticNative(10_000_000));
        Timing.time("intrinsics_4M", () -> intrinsics(4_000_000));
        Timing.time("switch_30M", () -> switches(30_000_000));
    }
}
