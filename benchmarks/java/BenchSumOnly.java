/**
 * Tightest possible interpreter benchmark — pure arithmetic in a hot
 * loop. No method calls, no allocs, no classloads. The 9 opcodes in
 * the loop body are: iload_2 ldc if_icmpge lload_0 iload_2 i2l ladd
 * lstore_0 iinc goto. Per-opcode profiling on this is a clean view of
 * dispatch + arithmetic cost only.
 *
 * 10M iter × 10 ops ≈ 100M opcodes per benchmark run.
 * Repeat 10× to give the profiler ~3-5 seconds of meaningful samples.
 */
public class BenchSumOnly {
    static long benchSum() {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            sum += i;
        }
        return sum;
    }
    public static void main(String[] args) {
        long t0 = System.currentTimeMillis();
        long total = 0;
        for (int i = 0; i < 20; i++) total += benchSum();
        long t1 = System.currentTimeMillis();
        System.out.println("sum_200M: " + (t1 - t0) + " ms (total=" + total + ")");
    }
}
