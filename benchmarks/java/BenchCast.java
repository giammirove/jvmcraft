/**
 * checkcast + instanceof + getstatic heavy bench (common in equals()/collections/generics).
 * Inner loop: instanceof test, checkcast, getstatic read.
 *   HotSpot: java -Xint BenchCast
 *   JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchCast
 */
public class BenchCast {
    static final int K = 3;           // getstatic target
    static Object[] pool;

    static int run(int iters) {
        int acc = 0;
        Object o = pool[0];
        for (int i = 0; i < iters; i++) {
            if (o instanceof Integer) {       // instanceof
                Integer n = (Integer) o;      // checkcast
                acc += n.intValue() + K;      // getstatic K
            } else {
                acc -= K;                     // getstatic K
            }
            o = pool[i & 3];                  // vary to defeat trivial prediction
        }
        return acc;
    }

    public static void main(String[] args) {
        pool = new Object[]{ Integer.valueOf(1), "s", Integer.valueOf(2), Integer.valueOf(3) };
        Timing.time("cast_20M", () -> run(20_000_000));
    }
}
