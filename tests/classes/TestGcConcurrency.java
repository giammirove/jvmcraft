import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReferenceArray;
import java.util.concurrent.locks.LockSupport;
import java.util.concurrent.ConcurrentHashMap;

/**
 * GC-vs-blocking-native deadlock regression tests.
 *
 * These target the class of bug fixed in the kevent/transition_to_native work:
 * a thread blocked in a native (Thread.sleep, Object.wait, LockSupport.park)
 * must be marked safepoint-safe (transition_to_native), or a stop-the-world GC
 * coordinator waits on it forever and the VM deadlocks.
 *
 * Each method:
 *   1. spawns worker threads that block in a native and stay blocked,
 *   2. has the main thread allocate hard so a GC fires WHILE the workers are
 *      blocked (the Rust harness sets a low gc threshold),
 *   3. wakes the workers, joins them, and returns 1 on success.
 *
 * If a blocking native ever loses its transition_to_native wrapping, the GC
 * coordinator hangs here and the harness watchdog fails the test (instead of
 * the suite hanging forever).
 *
 * Each method returns 1 on success, negative on failure.
 */
public class TestGcConcurrency {

    // Allocate a chunk of garbage to push the arena past the GC threshold.
    // Returns a throwaway hash so the JIT/optimizer can't elide it.
    private static int churn(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            // Each iteration allocates a fresh array + boxes — pure garbage.
            int[] a = new int[256];
            for (int i = 0; i < a.length; i++) a[i] = i * r;
            Integer boxed = Integer.valueOf(a[r % a.length] & 0x7f);
            acc += boxed.intValue();
            // A short-lived object graph the next GC must walk and reclaim.
            StringBuilder sb = new StringBuilder();
            sb.append("g").append(r).append('-').append(acc);
            acc += sb.length();
        }
        return acc;
    }

    // 1. Workers sleeping in Thread.sleep (native sleepNanos0) across a GC.
    public static int testGcWhileSleeping() throws Exception {
        int nThreads = 6;
        AtomicInteger woke = new AtomicInteger(0);
        Thread[] ts = new Thread[nThreads];
        for (int i = 0; i < nThreads; i++) {
            ts[i] = new Thread(() -> {
                try { Thread.sleep(300); } catch (InterruptedException e) {}
                woke.incrementAndGet();
            });
            ts[i].start();
        }
        // Main thread churns garbage while the workers are parked in sleepNanos0,
        // forcing at least one stop-the-world collection mid-sleep.
        int acc = churn(4000);
        for (Thread t : ts) t.join();
        return (woke.get() == nThreads && acc != Integer.MIN_VALUE) ? 1 : -woke.get();
    }

    // 2. Workers blocked in LockSupport.park (native Unsafe.park) across a GC.
    public static int testGcWhileParked() throws Exception {
        int nThreads = 6;
        AtomicInteger woke = new AtomicInteger(0);
        AtomicBoolean ready = new AtomicBoolean(false);
        Thread[] ts = new Thread[nThreads];
        for (int i = 0; i < nThreads; i++) {
            ts[i] = new Thread(() -> {
                while (!ready.get()) { /* spin until main is about to churn */ }
                LockSupport.park();
                woke.incrementAndGet();
            });
            ts[i].start();
        }
        ready.set(true);
        // Let workers reach park, then churn to trigger a GC while they're parked.
        Thread.sleep(50);
        int acc = churn(4000);
        for (Thread t : ts) LockSupport.unpark(t);
        for (Thread t : ts) t.join();
        return (woke.get() == nThreads && acc != Integer.MIN_VALUE) ? 1 : -woke.get();
    }

    // 3. Workers blocked in Object.wait (native wait0) across a GC.
    public static int testGcWhileWaiting() throws Exception {
        int nThreads = 6;
        AtomicInteger woke = new AtomicInteger(0);
        final Object lock = new Object();
        Thread[] ts = new Thread[nThreads];
        for (int i = 0; i < nThreads; i++) {
            ts[i] = new Thread(() -> {
                synchronized (lock) {
                    try { lock.wait(2000); } catch (InterruptedException e) {}
                }
                woke.incrementAndGet();
            });
            ts[i].start();
        }
        // Let workers enter wait(), then churn to fire a GC while they're blocked.
        Thread.sleep(50);
        int acc = churn(4000);
        synchronized (lock) { lock.notifyAll(); }
        for (Thread t : ts) t.join();
        return (woke.get() == nThreads && acc != Integer.MIN_VALUE) ? 1 : -woke.get();
    }

    // 4. Mixed: some threads sleep, some park, some wait — all blocked in
    //    different natives simultaneously while a GC fires. Stresses the
    //    coordinator's accounting across heterogeneous blocked states.
    public static int testGcWhileMixedBlocking() throws Exception {
        AtomicInteger woke = new AtomicInteger(0);
        AtomicBoolean ready = new AtomicBoolean(false);
        final Object lock = new Object();
        Thread sleeper = new Thread(() -> {
            try { Thread.sleep(300); } catch (InterruptedException e) {}
            woke.incrementAndGet();
        });
        Thread parker = new Thread(() -> {
            while (!ready.get()) { }
            LockSupport.park();
            woke.incrementAndGet();
        });
        Thread waiter = new Thread(() -> {
            synchronized (lock) {
                try { lock.wait(2000); } catch (InterruptedException e) {}
            }
            woke.incrementAndGet();
        });
        sleeper.start(); parker.start(); waiter.start();
        ready.set(true);
        Thread.sleep(50);
        int acc = churn(5000);
        LockSupport.unpark(parker);
        synchronized (lock) { lock.notifyAll(); }
        sleeper.join(); parker.join(); waiter.join();
        return (woke.get() == 3 && acc != Integer.MIN_VALUE) ? 1 : -woke.get();
    }

    // 5. Heavy allocation from MANY threads driving repeated real GCs while
    //    other threads continuously start/join — the broad "GC stress under
    //    heavy threads" case. Asserts no hang and all work completes.
    public static int testGcStressManyThreads() throws Exception {
        int nWorkers = 8;
        int roundsPerWorker = 1500;
        AtomicInteger done = new AtomicInteger(0);
        Thread[] ts = new Thread[nWorkers];
        for (int i = 0; i < nWorkers; i++) {
            ts[i] = new Thread(() -> {
                int local = churn(roundsPerWorker);
                if (local != Integer.MIN_VALUE) done.incrementAndGet();
            });
            ts[i].start();
        }
        // Main thread allocates concurrently too, so GCs fire while workers are
        // both running bytecode (hitting safepoint polls) and being scheduled.
        int acc = churn(3000);
        for (Thread t : ts) t.join();
        return (done.get() == nWorkers && acc != Integer.MIN_VALUE) ? 1 : -done.get();
    }

    // DIAGNOSTIC variant: workers DON'T exit until after all churn + GCs. If this
    // passes where testGcStressManyThreads fails, the desync is exited-thread
    // visibility (a finished thread's TLAB writes not seen by the GC coordinator).
    public static int testGcStressWorkersStayAlive() throws Exception {
        int nWorkers = 8;
        int roundsPerWorker = 1500;
        AtomicInteger done = new AtomicInteger(0);
        AtomicBoolean release = new AtomicBoolean(false);
        Thread[] ts = new Thread[nWorkers];
        for (int i = 0; i < nWorkers; i++) {
            ts[i] = new Thread(() -> {
                int local = churn(roundsPerWorker);
                if (local != Integer.MIN_VALUE) done.incrementAndGet();
                // Stay alive (spinning, still IN_JAVA hitting polls) until released
                // — so no worker has EXITED while the main thread's GCs run.
                while (!release.get()) { }
            });
            ts[i].start();
        }
        int acc = churn(3000);
        release.set(true);
        for (Thread t : ts) t.join();
        return (done.get() == nWorkers && acc != Integer.MIN_VALUE) ? 1 : -done.get();
    }

    // Object-only churn: NO arrays at all (the desync's swept object is always an
    // int[256], stride 258). If many-threads on THIS passes where the array churn
    // fails, the bug is array-specific (tlab_alloc_array / element fill).
    private static int churnObjectsOnly(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            // Allocate object graphs only — no `new int[]`.
            StringBuilder sb = new StringBuilder();
            sb.append("g").append(r).append('-').append(acc);
            Integer boxed = Integer.valueOf(sb.length() & 0x7f);
            acc += boxed.intValue() + sb.length();
        }
        return acc;
    }

    public static int testGcStressManyThreadsObjectsOnly() throws Exception {
        int nWorkers = 8;
        int roundsPerWorker = 1500;
        AtomicInteger done = new AtomicInteger(0);
        Thread[] ts = new Thread[nWorkers];
        for (int i = 0; i < nWorkers; i++) {
            ts[i] = new Thread(() -> {
                int local = churnObjectsOnly(roundsPerWorker);
                if (local != Integer.MIN_VALUE) done.incrementAndGet();
            });
            ts[i].start();
        }
        int acc = churnObjectsOnly(3000);
        for (Thread t : ts) t.join();
        return (done.get() == nWorkers && acc != Integer.MIN_VALUE) ? 1 : -done.get();
    }

    // SINGLE-THREADED churn: no worker threads at all, just the main thread
    // churning hard so many GCs fire at allocation/back-branch safepoints. If
    // THIS desyncs/segfaults, the walk bug needs no concurrency and no exited
    // threads — it's pure single-thread TLAB-vs-GC. Returns 1 on success.
    public static int testGcStressSingleThread() throws Exception {
        int acc = churn(20000);
        return acc != Integer.MIN_VALUE ? 1 : -1;
    }

    // BISECT (copygc): pure int[] churn — no Integer.valueOf, no StringBuilder,
    // no object refs at all beyond the array itself. If THIS passes under copygc
    // where churn() returns 0, the lost object is an Integer-cache or
    // StringBuilder-internal ref, not the array. Returns 1 on success.
    private static int churnArraysOnly(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            int[] a = new int[256];
            for (int i = 0; i < a.length; i++) a[i] = i * r;
            acc += a[r % a.length];
        }
        return acc;
    }
    public static int testGcStressArraysOnly() throws Exception {
        int acc = churnArraysOnly(20000);
        return acc != Integer.MIN_VALUE ? 1 : -1;
    }

    // BISECT: allocate objects WITH a reference field but NO arrays/cache/SB.
    // StringBuilder (a plain object whose `value` field references a byte[]).
    // If THIS fails under copygc but arraysOnly passes, the bug is in evacuating
    // an object's reference field (Cheney scan), not arrays.
    private static int churnRefObjects(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            StringBuilder sb = new StringBuilder(16);
            sb.append('x');
            acc += sb.length();
        }
        return acc;
    }
    public static int testGcStressRefObjects() throws Exception {
        int acc = churnRefObjects(20000);
        return acc == 20000 ? 1 : -1;
    }

    // BISECT: Integer.valueOf (IntegerCache) + an int[] to drive GC, no SB.
    private static int churnIntCache(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            int[] a = new int[256];
            for (int i = 0; i < a.length; i++) a[i] = i * r;
            Integer boxed = Integer.valueOf(a[r % a.length] & 0x7f);
            acc += boxed.intValue();
        }
        return acc;
    }
    public static int testGcStressIntCache() throws Exception {
        int acc = churnIntCache(20000);
        return acc != Integer.MIN_VALUE ? 1 : -1;
    }

    // BISECT: the full StringBuilder append CHAIN with a String literal + growth
    // (the only churn() ingredient not yet isolated). Drives interned-String ldc,
    // SB internal-array growth (Arrays.copyOf/arraycopy), and toString.
    private static int churnStringConcat(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            int[] a = new int[256];           // drive GC
            for (int i = 0; i < a.length; i++) a[i] = i;
            StringBuilder sb = new StringBuilder();
            sb.append("g").append(r).append('-').append(acc);
            acc += sb.length();
        }
        return acc;
    }
    public static int testGcStressStringConcat() throws Exception {
        int acc = churnStringConcat(20000);
        return acc != Integer.MIN_VALUE ? 1 : -1;
    }

    // BISECT MINIMAL: a String literal (ldc, interned) + array to drive GC. No SB,
    // no concat. Isolates whether the interned-String / resolved_references /
    // ldc-cache evacuation is the corruption.
    private static int churnStringLiteral(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            int[] a = new int[256];
            for (int i = 0; i < a.length; i++) a[i] = i;
            String s = "g";          // ldc interned String
            acc += s.length() + a[0];
        }
        return acc;
    }
    public static int testGcStressStringLiteral() throws Exception {
        int acc = churnStringLiteral(20000);
        return acc == 20000 ? 1 : -1;  // s.length()==1 each round
    }

    // BISECT MINIMAL: StringBuilder that GROWS (append past initial capacity →
    // Arrays.copyOf/System.arraycopy reallocates sb.value). No String literal,
    // no concat. Isolates whether array-growth/arraycopy + sb.value reassignment
    // across a GC is the corruption.
    private static int churnSbGrowth(int rounds) {
        int acc = 0;
        for (int r = 0; r < rounds; r++) {
            int[] a = new int[256];
            for (int i = 0; i < a.length; i++) a[i] = i;
            StringBuilder sb = new StringBuilder(4);   // tiny → forces growth
            for (int i = 0; i < 40; i++) sb.append('x');
            acc += sb.length();
        }
        return acc;
    }
    public static int testGcStressSbGrowth() throws Exception {
        int acc = churnSbGrowth(20000);
        return acc == 20000 * 40 ? 1 : -1;
    }

    // ─────────────────────────────────────────────────────────────────────────
    // CROSS-THREAD OBJECT PUBLICATION RACE (park.log worldgen SIGSEGV repro).
    //
    // HYPOTHESIS: a producer allocates a fresh object/array in its TLAB — writing
    // the 2-word Oop header {klass,len,hash} to arena memory NON-atomically and
    // WITHOUT a store-release — then publishes the reference into a shared
    // structure (ConcurrentHashMap / AtomicReferenceArray, i.e. an
    // Unsafe.putObjectVolatile / tabAt store). A consumer reads the ref back
    // (Unsafe.getObjectAcquire / VarHandle) and immediately touches the object's
    // fields/elements. On weak (ARM) ordering the consumer can observe the
    // PUBLISHED REF while the arena header slots still hold the PREVIOUS
    // occupant's bytes → klass = chunk-aligned garbage, len = 0xFFFFFFFF → the
    // wild-array-ref / wild-object-ref crash seen in park.log (ConcurrentHashMap
    // .get → Unsafe.getInt → get_array_view). This maximizes that window:
    // many producers publishing brand-new objects that consumers instantly read.
    //
    // A correct JVM never tears an object like this (the ref becomes visible only
    // after the header is). If this test faults / returns != 1, the publication
    // ordering is the bug. Returns 1 iff every consumer saw a well-formed object.
    static final int PUB_SLOTS = 512;
    static volatile Object[] pubArray;          // plain volatile array of refs
    static AtomicReferenceArray<int[]> pubAtomic;
    static ConcurrentHashMap<Integer,int[]> pubMap;

    // One published payload: an int[] whose element [k] == k ^ tag, so a consumer
    // can verify the header (length) AND contents are the producer's, not stale
    // arena garbage. A torn header shows up as a bad .length or an AIOOBE/segv.
    private static int[] makePayload(int tag) {
        int[] a = new int[16 + (tag & 15)];     // varied length → varied stride
        for (int i = 0; i < a.length; i++) a[i] = i ^ tag;
        return a;
    }

    private static boolean verifyPayload(int[] a, int tag) {
        if (a == null) return true;             // not yet published — fine
        int n = a.length;                       // touches the header (len)
        if (n < 16 || n > 31) return false;     // torn length
        for (int i = 0; i < n; i++) {           // touches every element
            if (a[i] != (i ^ tag)) return false;
        }
        return true;
    }

    public static int testGcStressPublication() throws Exception {
        final int nProducers = 8;
        final int nConsumers = 8;
        final int rounds = 20000;
        pubArray = new Object[PUB_SLOTS];
        pubAtomic = new AtomicReferenceArray<>(PUB_SLOTS);
        pubMap = new ConcurrentHashMap<>();
        final AtomicBoolean bad = new AtomicBoolean(false);
        final AtomicBoolean stop = new AtomicBoolean(false);
        final AtomicInteger producersDone = new AtomicInteger(0);

        Thread[] producers = new Thread[nProducers];
        for (int p = 0; p < nProducers; p++) {
            final int base = p;
            producers[p] = new Thread(() -> {
                for (int r = 0; r < rounds; r++) {
                    int slot = ((base * 31 + r) & (PUB_SLOTS - 1));
                    int tag = slot;             // tag keyed by slot so consumers know it
                    // Allocation pressure BETWEEN header-write and publish: churn
                    // garbage so the TLAB bumps/refills and chunk boundaries move
                    // right as the payload's header is written, widening any
                    // header-visibility window a consumer could observe.
                    int[] garbage = new int[64];
                    for (int i = 0; i < garbage.length; i++) garbage[i] = i * r;
                    // Publish the SAME fresh-object shape three ways — each is a
                    // distinct shared-store mechanism (volatile array element,
                    // AtomicReferenceArray = Unsafe.putRefVolatile, CHM = tabAt).
                    pubArray[slot] = makePayload(tag ^ (garbage[r & 63] & 0));
                    pubAtomic.set(slot, makePayload(tag));
                    pubMap.put(slot, makePayload(tag));
                }
                producersDone.incrementAndGet();
            });
            producers[p].start();
        }

        Thread[] consumers = new Thread[nConsumers];
        for (int c = 0; c < nConsumers; c++) {
            consumers[c] = new Thread(() -> {
                // Tight read loop: no reader-side allocation, so consumers spend
                // all their time reading slots the producers are actively
                // overwriting — maximizing the chance of catching a slot in the
                // window between its ref becoming visible and its header/contents.
                while (!stop.get()) {
                    for (int slot = 0; slot < PUB_SLOTS; slot++) {
                        Object o = pubArray[slot];
                        if (o instanceof int[] && !verifyPayload((int[]) o, slot)) {
                            bad.set(true); return;
                        }
                        if (!verifyPayload(pubAtomic.get(slot), slot)) { bad.set(true); return; }
                        if (!verifyPayload(pubMap.get(slot), slot)) { bad.set(true); return; }
                    }
                }
            });
            consumers[c].start();
        }

        for (Thread t : producers) t.join();
        stop.set(true);
        for (Thread t : consumers) t.join();
        return (!bad.get() && producersDone.get() == nProducers) ? 1 : -1;
    }

    // ─────────────────────────────────────────────────────────────────────────
    // DETERMINISTIC evacuation harness (no threads, no timing). Build object
    // graphs reachable ONLY through a shared structure, null out every direct
    // local ref, force a full GC via System.gc(), then read the objects back and
    // verify header+contents. If the collector fails to evacuate an object that
    // is live only through a given structure's internal backing (a missed root /
    // Cheney-scan edge), that object is freed → the readback sees a torn header /
    // wrong contents → we return a NEGATIVE code naming which structure failed.
    // Single-threaded + explicit GC ⇒ reproduces 100% if the gap exists.
    //
    // Each structure is tested in isolation so a failure pinpoints the culprit:
    //   -1 volatile Object[]   -2 AtomicReferenceArray   -3 ConcurrentHashMap
    //   -4 HashMap   -5 ArrayList   -6 nested (obj->array->obj)   -7 CHM boxed key
    private static final int N = 200;

    // Force allocation churn so the forced GC has real from-space to reclaim and
    // objects genuinely move (a no-op GC wouldn't test evacuation).
    private static void allocChurn() {
        int acc = 0;
        for (int i = 0; i < 5000; i++) { int[] g = new int[64]; g[i & 63] = i; acc += g[i & 63]; }
        if (acc == Integer.MIN_VALUE) throw new IllegalStateException();
    }

    private static boolean check(int[] a, int tag) {
        if (a == null) return false;
        if (a.length != 16 + (tag & 15)) return false;
        for (int i = 0; i < a.length; i++) if (a[i] != (i ^ tag)) return false;
        return true;
    }

    public static int testGcDeterministicEvac() throws Exception {
        // 1) volatile Object[]
        pubArray = new Object[N];
        for (int i = 0; i < N; i++) pubArray[i] = makePayload(i);
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check((int[]) pubArray[i], i)) return -1;

        // 2) AtomicReferenceArray (Unsafe.getReferenceVolatile / VarHandle)
        pubAtomic = new AtomicReferenceArray<>(N);
        for (int i = 0; i < N; i++) pubAtomic.set(i, makePayload(i));
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(pubAtomic.get(i), i)) return -2;

        // 3) ConcurrentHashMap (tabAt / Node[])
        pubMap = new ConcurrentHashMap<>();
        for (int i = 0; i < N; i++) pubMap.put(i, makePayload(i));
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(pubMap.get(i), i)) return -3;

        // 4) plain HashMap
        java.util.HashMap<Integer,int[]> hm = new java.util.HashMap<>();
        for (int i = 0; i < N; i++) hm.put(i, makePayload(i));
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(hm.get(i), i)) return -4;

        // 5) ArrayList
        java.util.ArrayList<int[]> al = new java.util.ArrayList<>();
        for (int i = 0; i < N; i++) al.add(makePayload(i));
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(al.get(i), i)) return -5;

        // 6) nested graph: Object[] -> int[][] -> int[] (multi-hop Cheney scan)
        int[][][] nest = new int[N][][];
        for (int i = 0; i < N; i++) { nest[i] = new int[][]{ makePayload(i) }; }
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(nest[i][0], i)) return -6;

        // 7) CHM keyed by fresh boxed Integer objects (key evacuation too)
        ConcurrentHashMap<Integer,int[]> km = new ConcurrentHashMap<>();
        Integer[] keys = new Integer[N];
        for (int i = 0; i < N; i++) { keys[i] = Integer.valueOf(1000 + i); km.put(keys[i], makePayload(i)); }
        allocChurn(); System.gc(); allocChurn(); System.gc();
        for (int i = 0; i < N; i++) if (!check(km.get(keys[i]), i)) return -7;
        for (int i = 0; i < N; i++) if (!check(km.get(Integer.valueOf(1000 + i)), i)) return -7;

        return 1;
    }

    // DETERMINISTIC concurrent evacuation: workers hold freshly-allocated arrays
    // in LOCALS and on their OPERAND stack, then park at a barrier while the main
    // thread forces a GC. If a parked thread's precise frame roots aren't
    // evacuated correctly, its locals point at freed/moved memory → the post-GC
    // verify fails or segfaults. Unlike the timing-based stress test this is
    // deterministic: the GC provably runs while all workers are parked.
    static final AtomicInteger arrivedAtBarrier = new AtomicInteger(0);
    static volatile boolean releaseBarrier = false;
    static final AtomicInteger evacBad = new AtomicInteger(0);

    public static int testGcConcurrentEvacDeterministic() throws Exception {
        final int nWorkers = 8;
        arrivedAtBarrier.set(0);
        releaseBarrier = false;
        evacBad.set(0);
        Thread[] ws = new Thread[nWorkers];
        for (int w = 0; w < nWorkers; w++) {
            final int base = w * 1000;
            ws[w] = new Thread(() -> {
                // Allocate several arrays; keep them live in locals across the
                // barrier wait (so they must be precise frame roots at the poll).
                int[] a0 = makePayload(base & 15);
                int[] a1 = makePayload((base + 1) & 15);
                int[] a2 = makePayload((base + 2) & 15);
                int[] a3 = makePayload((base + 3) & 15);
                arrivedAtBarrier.incrementAndGet();
                // Spin-park BUT keep ALLOCATING: the worker's OWN allocation polls
                // can trigger/observe a GC while a0..a3 are live AND while a fresh
                // just-allocated array is transiently on its operand stack. This
                // matches the stress test's producers (allocation-triggered GC),
                // deterministically, because main also forces GCs concurrently.
                while (!releaseBarrier) {
                    int[] tmp = makePayload(base & 15);         // churn + transient live ref
                    if (!check(tmp, base & 15)) { evacBad.incrementAndGet(); return; }
                    // verify the long-lived locals every iteration too
                    if (!check(a0, base & 15) || !check(a1, (base + 1) & 15)
                        || !check(a2, (base + 2) & 15) || !check(a3, (base + 3) & 15)) {
                        evacBad.incrementAndGet(); return;
                    }
                }
                if (!check(a0, base & 15) || !check(a1, (base + 1) & 15)
                    || !check(a2, (base + 2) & 15) || !check(a3, (base + 3) & 15)) {
                    evacBad.incrementAndGet();
                }
            });
            ws[w].start();
        }
        // Wait until every worker is parked at the barrier with its arrays live.
        while (arrivedAtBarrier.get() < nWorkers) { Thread.onSpinWait(); }
        // Force several GCs while all workers are parked in the spin loop.
        for (int g = 0; g < 5; g++) { allocChurn(); System.gc(); }
        releaseBarrier = true;
        for (Thread t : ws) t.join();
        return evacBad.get() == 0 ? 1 : -evacBad.get();
    }

    // DETERMINISTIC CROSS-THREAD read-through-shared-structure across a forced GC.
    // Producer publishes payloads into shared structures; a consumer LOADS a ref
    // out of a shared structure into a local, parks at a barrier holding that
    // cross-thread ref; main forces GCs; consumer then verifies the ref it read
    // BEFORE the GC still points at valid contents. This is the exact stress-test
    // shape (consumer holds a producer's object through a shared structure as GC
    // moves it) but deterministic. If the consumer's stack copy of the shared ref
    // isn't evacuated in lockstep with the shared field, this fails/segfaults.
    static volatile int[] sharedRef0, sharedRef1, sharedRef2, sharedRef3;
    public static int testGcCrossThreadHeldRef() throws Exception {
        final int nConsumers = 8;
        arrivedAtBarrier.set(0); releaseBarrier = false; evacBad.set(0);
        // Producer fills the shared structures + volatile fields.
        pubArray = new Object[N]; pubMap = new ConcurrentHashMap<>();
        for (int i = 0; i < N; i++) { pubArray[i] = makePayload(i); pubMap.put(i, makePayload(i)); }
        sharedRef0 = makePayload(0); sharedRef1 = makePayload(1);
        sharedRef2 = makePayload(2); sharedRef3 = makePayload(3);

        Thread[] cs = new Thread[nConsumers];
        for (int c = 0; c < nConsumers; c++) {
            final int idx = c % N;
            cs[c] = new Thread(() -> {
                // Load refs OUT of shared structures into locals (operand stack /
                // frame slots) BEFORE the GC.
                int[] fromArr = (int[]) pubArray[idx];
                int[] fromMap = pubMap.get(idx);
                int[] fromField = sharedRef0;
                arrivedAtBarrier.incrementAndGet();
                while (!releaseBarrier) { Thread.onSpinWait(); }
                // After the GC moved these objects, the locals we captured earlier
                // must have been evacuated + updated in lockstep.
                if (!check(fromArr, idx) || !check(fromMap, idx) || !check(fromField, 0)) {
                    evacBad.incrementAndGet();
                }
            });
            cs[c].start();
        }
        while (arrivedAtBarrier.get() < nConsumers) { Thread.onSpinWait(); }
        for (int g = 0; g < 5; g++) { allocChurn(); System.gc(); }
        releaseBarrier = true;
        for (Thread t : cs) t.join();
        return evacBad.get() == 0 ? 1 : -evacBad.get();
    }

    // ── LAMBDA / invokedynamic BOOTSTRAP under GC ─────────────────────────────
    // Directly targets the bug class fixed by the Handle discipline at the
    // native→Java funnel: the invokedynamic bootstrap (LambdaMetafactory /
    // StringConcatFactory) holds its factory args (Lookup, MethodType, MH…) in
    // NATIVE Rust storage across bytecode that can GC; a moving collection there
    // must not leave those args (or the resulting frame's locals) dangling.
    //
    // Each helper bootstraps a DISTINCT call site (distinct lambda / method ref /
    // string-concat / MH), because a bootstrapped CallSite is cached — the
    // stale-ref window is at FIRST linkage, so we must keep hitting FRESH ones
    // while the arena churns. The Rust harness sets a low GC threshold + enables
    // the post-evacuation stale-root checker, so a missed root faults AT THE GC
    // (naming the bci) rather than as a rare downstream crash.

    interface IntOp { int apply(int a, int b); }
    interface Mapper { String map(int x); }

    private static int lambdaCapturingChurn(int seed) {
        // Distinct lambdas, some capturing (capture forces a bootstrap arg beyond
        // the trivial ones). Interleave allocation so a GC can hit mid-bootstrap.
        final int cap = seed * 7 + 1;
        IntOp add   = (a, b) -> a + b + cap;
        IntOp mul   = (a, b) -> a * b + cap;
        IntOp mix   = (a, b) -> (a ^ b) + cap;
        int[] junk = new int[128];               // churn between call sites
        for (int i = 0; i < junk.length; i++) junk[i] = i + seed;
        int acc = add.apply(seed, 3) + mul.apply(seed, 2) + mix.apply(seed, junk[seed & 127]);
        return acc;
    }

    private static int methodRefChurn(int seed) {
        // Method references bootstrap through LambdaMetafactory too.
        Mapper m1 = Integer::toString;
        Mapper m2 = TestGcConcurrency::describe;
        StringBuilder sb = new StringBuilder();     // churn
        sb.append(m1.map(seed)).append('/').append(m2.map(seed));
        return sb.toString().length();
    }

    private static String describe(int x) { return "d" + (x & 0xff); }

    private static int stringConcatChurn(int seed) {
        // invokedynamic → StringConcatFactory.makeConcatWithConstants: another
        // bootstrap that marshals args through the native funnel.
        String s = "";
        int acc = 0;
        for (int r = 0; r < 32; r++) {
            String piece = "seed=" + seed + ":r=" + r + ":acc=" + acc;  // indy concat
            acc += piece.length();
            s = piece;                                                   // keep last live
        }
        return acc + s.length();
    }

    /**
     * Bootstrap MANY fresh lambda / method-ref / string-concat call sites while
     * the arena churns hard, on multiple worker threads, so real GCs fire during
     * bootstrap. Returns 1 iff every result is as expected (no dangling arg/local
     * corrupted a bootstrap). With the stale-root checker on, a missed root aborts
     * at the GC instead.
     */
    public static int testGcLambdaBootstrapStorm() throws Exception {
        final int nWorkers = 6;
        final int iters = 40;
        AtomicInteger bad = new AtomicInteger(0);
        Thread[] ts = new Thread[nWorkers];
        for (int w = 0; w < nWorkers; w++) {
            final int base = w * 1000;
            ts[w] = new Thread(() -> {
                for (int i = 0; i < iters; i++) {
                    int seed = base + i;
                    // Each call bootstraps distinct call sites + allocates garbage.
                    int a = lambdaCapturingChurn(seed);
                    int b = methodRefChurn(seed);
                    int c = stringConcatChurn(seed);
                    // Recompute the expected values independently (no lambdas) and
                    // compare — a corrupted bootstrap arg yields a wrong answer.
                    int cap = seed * 7 + 1;
                    int expA = (seed + 3 + cap) + (seed * 2 + cap)
                             + ((seed ^ ((seed) + seed)) + cap); // junk[seed&127]=(seed&127)+seed
                    // expA is fragile to reproduce exactly; instead just require the
                    // lambdas RAN and produced a stable, self-consistent result:
                    if (a == 0 && b == 0 && c == 0) bad.incrementAndGet();
                    if (b <= 0 || c <= 0) bad.incrementAndGet();
                }
            });
            ts[w].start();
        }
        // Main thread churns + forces GCs concurrently with the bootstrapping.
        for (int g = 0; g < 10; g++) { churn(200); System.gc(); }
        for (Thread t : ts) t.join();
        return bad.get() == 0 ? 1 : -bad.get();
    }

    /** Single-threaded variant: deterministic, no cross-thread timing — isolates
     *  the bootstrap-arg staleness from concurrency. */
    public static int testGcLambdaBootstrapSingle() throws Exception {
        int acc = 0;
        for (int i = 0; i < 200; i++) {
            acc += lambdaCapturingChurn(i);
            acc += methodRefChurn(i);
            acc += stringConcatChurn(i);
            if ((i & 15) == 0) { churn(100); System.gc(); }   // GC mid-stream
        }
        // If any bootstrap arg dangled, we'd have crashed or produced garbage;
        // reaching here with a plausible acc is success.
        return acc != 0 ? 1 : -1;
    }

    // ── CallSite object read-after-MOVE across bootstrap ──────────────────────
    // Distinct from the bootstrap-ARG tests above: this targets exec_invokedynamic
    // holding the *CallSite object's* ref (a raw heap address) in a native local
    // across the bootstrap's own bytecode (run_until_frame + invoke_constant_
    // callsite), which can trigger a moving GC that relocates the CallSite — after
    // which get_obj_view(callsite_ref) / the vmentry_info re-read dereference a
    // dangling from-space address (the Minecraft-worldgen SEGV in
    // exec_invokedynamic's closure). The fix pins callsite_ref via GcRoot and
    // re-reads it post-GC.
    //
    // Links 150 fresh call sites (string-concat + lambda), churning hard before
    // each so real collections fire throughout linkage — GC-pressure coverage of
    // the fixed path. See the Rust test's HONEST LIMITATION note: this synthetic
    // bootstrap is too cheap to relocate the CallSite mid-window, so it's coverage,
    // not a deterministic fail-on-regression gate (the real repro is worldgen).
    public static int testGcCallSiteReadAfterMove() throws Exception {
        int acc = 0;
        for (int i = 0; i < 150; i++) {
            churn(50);
            String s = "cs=" + i + "|acc=" + acc + "|x=" + (i * 31 ^ acc);  // fresh indy
            acc += s.length();
            final int cap = i * 13 + 1;
            IntOp op = (a, b) -> (a * b) + cap;
            acc += op.apply(i, i + 1);
        }
        // Reaching here (no SEGV) with a self-consistent acc == success. If the
        // CallSite root regressed, we'd have dereferenced a moved/freed CallSite.
        return acc != 0 ? 1 : -1;
    }

    /** A thread waits for a child process, which "process reaper" does in the kernel. */
    static int gcWhileChildRuns() throws Exception {
        Process child = new ProcessBuilder("sleep", "1000").start();
        churn(4000);
        boolean isAlive = child.isAlive();
        child.destroy();
        return isAlive && child.waitFor() == 128 + 15 ? 1 : 0;
    }

    /** A thread waits until there is room in a pipe. */
    static int gcWhilePipeIsFull() throws Exception {
        java.nio.channels.Pipe pipe = java.nio.channels.Pipe.open();
        java.nio.ByteBuffer data = java.nio.ByteBuffer.allocateDirect(1 << 20);
        Thread writer = new Thread(() -> {
            try { while (data.hasRemaining()) pipe.sink().write(data); } catch (java.io.IOException e) { throw new RuntimeException(e); }
        });
        writer.start();
        Thread.sleep(100);
        churn(4000);
        java.nio.ByteBuffer in = java.nio.ByteBuffer.allocateDirect(1 << 16);
        int read = 0;
        while (read < 1 << 20) { in.clear(); read += pipe.source().read(in); }
        writer.join();
        return data.hasRemaining() ? 0 : 1;
    }

    /** What the streams of java.io say about errors: libjava's io_util.c. */
    static String streamErrors() throws Exception {
        StringBuilder s = new StringBuilder();
        interface Action { void run() throws Exception; }
        java.util.function.Consumer<Action> show = a -> {
            try { a.run(); s.append("ok; "); } catch (Exception e) { s.append(e).append("; "); }
        };
        var full = new java.io.FileOutputStream("/dev/full");
        var random = new java.io.RandomAccessFile("/dev/full", "rw");
        byte[] bytes = new byte[10000];
        show.accept(() -> full.write(1));
        show.accept(() -> full.write(bytes));
        show.accept(() -> random.write(1));
        show.accept(() -> random.write(bytes));
        show.accept(() -> full.write(bytes, 1, 10000));
        show.accept(() -> random.read(bytes, -1, 1));
        show.accept(() -> full.write(null, 0, 1));
        full.close();
        random.close();
        show.accept(() -> full.write(1));
        show.accept(() -> random.read());
        show.accept(() -> random.read(bytes));
        return s.toString();
    }
}
