/**
 * Multi-threading benchmark — measures thread scaling and lock contention.
 *
 * Run on real JVM: java -Xint BenchThreads
 * Run on JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchThreads
 *
 * Each test runs a fixed TOTAL amount of work, split across T threads. Ideal
 * scaling: wall-clock time falls as T rises. If it stays flat or rises, threads
 * are contending on a shared lock (alloc_lock, monitor table, CAS lock) or the
 * runtime serializes execution.
 */
public class BenchThreads {

    // ── 1. Pure CPU work, NO shared state ────────────────────────────────
    // Each thread sums a disjoint slice. No allocation, no locks. This is the
    // baseline: it should scale near-linearly with cores. If it doesn't, the
    // interpreter itself serializes (global execution lock / RwLock write guard).
    static long cpuWork(int iters) {
        long sum = 0;
        for (int i = 0; i < iters; i++) {
            sum += (i * 1103515245L + 12345L) & 0x7FFFFFFFL;
        }
        return sum;
    }

    static long benchCpuScaling(int threads, int totalIters) throws InterruptedException {
        int per = totalIters / threads;
        final long[] results = new long[threads];
        Thread[] ts = new Thread[threads];
        for (int t = 0; t < threads; t++) {
            final int idx = t;
            ts[t] = new Thread(() -> results[idx] = cpuWork(per));
        }
        for (Thread th : ts) th.start();
        for (Thread th : ts) th.join();
        long total = 0;
        for (long r : results) total += r;
        return total;
    }

    // ── 2. Parallel allocation ───────────────────────────────────────────
    // Each thread allocates many small objects. Allocation takes alloc_lock,
    // so this stresses allocator contention. Ideal: scales with cores (HotSpot
    // uses per-thread TLABs). Our single global alloc_lock will serialize.
    static int allocWork(int count) {
        int acc = 0;
        for (int i = 0; i < count; i++) {
            int[] a = new int[4];
            a[0] = i;
            acc += a[0];
        }
        return acc;
    }

    static long benchAllocScaling(int threads, int totalAllocs) throws InterruptedException {
        int per = totalAllocs / threads;
        final int[] results = new int[threads];
        Thread[] ts = new Thread[threads];
        for (int t = 0; t < threads; t++) {
            final int idx = t;
            ts[t] = new Thread(() -> results[idx] = allocWork(per));
        }
        for (Thread th : ts) th.start();
        for (Thread th : ts) th.join();
        long total = 0;
        for (int r : results) total += r;
        return total;
    }

    // ── 3. Uncontended synchronized ──────────────────────────────────────
    // Each thread locks its OWN object many times. No cross-thread contention,
    // but every monitorenter/exit hits the global monitor-table Mutex<HashMap>.
    // Ideal: scales (per-object monitors). Our global table serializes lookups.
    static class Counter {
        int value;
        synchronized void inc() { value++; }
    }

    static long benchSyncUncontended(int threads, int totalLocks) throws InterruptedException {
        int per = totalLocks / threads;
        Thread[] ts = new Thread[threads];
        final Counter[] counters = new Counter[threads];
        for (int t = 0; t < threads; t++) counters[t] = new Counter();
        for (int t = 0; t < threads; t++) {
            final Counter c = counters[t];
            ts[t] = new Thread(() -> { for (int i = 0; i < per; i++) c.inc(); });
        }
        for (Thread th : ts) th.start();
        for (Thread th : ts) th.join();
        long total = 0;
        for (Counter c : counters) total += c.value;
        return total;
    }

    // ── 4. Contended synchronized ────────────────────────────────────────
    // All threads lock the SAME object. Real lock contention — measures monitor
    // enter/exit + park/unpark efficiency under contention.
    static long benchSyncContended(int threads, int totalLocks) throws InterruptedException {
        int per = totalLocks / threads;
        final Counter shared = new Counter();
        Thread[] ts = new Thread[threads];
        for (int t = 0; t < threads; t++) {
            ts[t] = new Thread(() -> { for (int i = 0; i < per; i++) shared.inc(); });
        }
        for (Thread th : ts) th.start();
        for (Thread th : ts) th.join();
        return shared.value;
    }

    public static void main(String[] args) throws Exception {
        final int CPU_ITERS    = 60_000_000;
        final int ALLOC_COUNT  = 6_000_000;
        final int SYNC_LOCKS   = 6_000_000;

        // CPU scaling: 1, 2, 4 threads — same total work
        Timing.time("cpu_1t", () -> benchCpuScaling(1, CPU_ITERS));
        Timing.time("cpu_2t", () -> benchCpuScaling(2, CPU_ITERS));
        Timing.time("cpu_4t", () -> benchCpuScaling(4, CPU_ITERS));

        // Allocation scaling
        Timing.time("alloc_1t", () -> benchAllocScaling(1, ALLOC_COUNT));
        Timing.time("alloc_2t", () -> benchAllocScaling(2, ALLOC_COUNT));
        Timing.time("alloc_4t", () -> benchAllocScaling(4, ALLOC_COUNT));

        // Uncontended synchronized
        Timing.time("sync_uncont_1t", () -> benchSyncUncontended(1, SYNC_LOCKS));
        Timing.time("sync_uncont_4t", () -> benchSyncUncontended(4, SYNC_LOCKS));

        // Contended synchronized
        Timing.time("sync_cont_4t", () -> benchSyncContended(4, SYNC_LOCKS));

        System.out.println("DONE");
    }
}
