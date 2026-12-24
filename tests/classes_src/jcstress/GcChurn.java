package jcstress;

import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReferenceArray;

/**
 * Many-thread, high-GC-frequency stress — closer to the Minecraft worldgen
 * profile than the 2-actor MicroStress shapes. Worldgen runs many chunk-worker
 * threads that allocate heavily (churning the copying GC) while mutating a
 * shared object graph (the chunk/ticket tables). The suspected livelock is a
 * scheduling/data-flow bug under exactly that load, so we hammer it here:
 *
 *  - N threads each allocate garbage in a tight loop (force frequent GC),
 *  - publish freshly-allocated objects into a SHARED structure (CHM +
 *    AtomicReferenceArray) that the copying GC must keep repointing as it moves
 *    objects across safepoints,
 *  - a verifier reads every published object back and checks its identity tag.
 *
 * A copying-GC bug that fails to update a shared ref across a move shows up as
 * a wild pointer (CRASH/SIGSEGV) or a mismatched tag (CORRUPTION); a safepoint
 * bug shows up as a HANG. Run to completion = the moving-GC invariant holds
 * under worldgen-like contention.
 *
 * Usage: GcChurn [threads] [rounds] [perRound]
 */
public class GcChurn {

    static final class Tagged {
        final int tag;
        final int[] filler;                 // give the GC something to move
        Tagged(int tag) { this.tag = tag; this.filler = new int[16]; filler[0] = tag; }
    }

    public static void main(String[] args) throws Exception {
        int threads  = args.length > 0 ? Integer.parseInt(args[0]) : 8;
        int rounds   = args.length > 1 ? Integer.parseInt(args[1]) : 200;
        int perRound = args.length > 2 ? Integer.parseInt(args[2]) : 500;

        final int slots = threads * perRound;
        final AtomicReferenceArray<Tagged> pub = new AtomicReferenceArray<>(slots);
        final ConcurrentHashMap<Integer, Tagged> map = new ConcurrentHashMap<>();
        final AtomicInteger corruptions = new AtomicInteger();
        final AtomicInteger nulls = new AtomicInteger();

        System.out.println("[GCCHURN] " + threads + " threads x " + rounds
            + " rounds x " + perRound + " allocs (" + slots + " shared slots)");

        long start = System.currentTimeMillis();
        for (int r = 0; r < rounds; r++) {
            final int round = r;
            Thread[] ts = new Thread[threads];
            for (int ti = 0; ti < threads; ti++) {
                final int base = ti * perRound;
                ts[ti] = new Thread(() -> {
                    for (int i = 0; i < perRound; i++) {
                        int tag = (round << 20) ^ (base + i);
                        Tagged obj = new Tagged(tag);
                        // churn: allocate short-lived garbage to drive GC cycles
                        for (int g = 0; g < 8; g++) { int[] junk = new int[32]; junk[0] = g; }
                        pub.set(base + i, obj);
                        map.put(base + i, obj);
                    }
                });
            }
            for (Thread t : ts) t.start();
            for (Thread t : ts) {
                t.join(10_000);
                if (t.isAlive()) { System.out.println("   *** HANG in round " + round + " ***"); System.exit(2); }
            }
            // verify every published object survived GC with identity + tag intact
            for (int ti = 0; ti < threads; ti++) {
                int base = ti * perRound;
                for (int i = 0; i < perRound; i++) {
                    int expect = (round << 20) ^ (base + i);
                    Tagged a = pub.get(base + i);
                    Tagged b = map.get(base + i);
                    if (a == null || b == null) { nulls.incrementAndGet(); continue; }
                    if (a.tag != expect || a.filler[0] != expect) corruptions.incrementAndGet();
                    if (a != b) corruptions.incrementAndGet();   // both refs must be the SAME (moved) object
                }
            }
        }
        long ms = System.currentTimeMillis() - start;
        int c = corruptions.get(), n = nulls.get();
        System.out.println("[GCCHURN] done in " + ms + "ms : corruptions=" + c + " nulls=" + n);
        boolean ok = (c == 0 && n == 0);
        System.out.println("[GCCHURN] " + (ok ? "OK" : "FAIL"));
        System.exit(ok ? 0 : 1);
    }
}
