package jcstress;

import java.util.concurrent.atomic.AtomicInteger;

/**
 * Monitor + wait/notify stress under a moving GC. Exercises the object-monitor
 * machinery (synchronized, Object.wait/notify) while the copying GC relocates
 * the very objects being used as monitors — the "durable table keyed by a
 * movable oop" hazard (a monitor table keyed by the lock object's address must
 * be rekeyed when the GC moves that object; see project_gc_tlab_walk_desync).
 *
 * Each round spins up a producer/consumer pair that hand off through a bounded
 * buffer guarded by wait/notify on a shared lock, while ALL threads allocate
 * hard to drive GC. A lost/duplicated item (buffer accounting off) = a monitor
 * that failed across a move; a HANG = a notify lost against a rekeyed monitor.
 *
 * Usage: MonitorChurn [pairs] [rounds] [itemsPerRound]
 */
public class MonitorChurn {

    // Bounded 1-slot handoff guarded by wait/notify on `this`.
    static final class Box {
        private Object item;                 // the moving payload
        private boolean full;
        synchronized void put(Object o) throws InterruptedException {
            while (full) wait();
            item = o; full = true; notifyAll();
        }
        synchronized Object take() throws InterruptedException {
            while (!full) wait();
            Object o = item; item = null; full = false; notifyAll();
            return o;
        }
    }

    static final class Payload {
        final int id; final int[] filler;
        Payload(int id) { this.id = id; this.filler = new int[8]; filler[0] = id; }
    }

    public static void main(String[] a) throws Exception {
        int pairs = a.length > 0 ? Integer.parseInt(a[0]) : 4;
        int rounds = a.length > 1 ? Integer.parseInt(a[1]) : 50;
        int items = a.length > 2 ? Integer.parseInt(a[2]) : 100;

        System.out.println("[MONITORCHURN] " + pairs + " pairs x " + rounds
            + " rounds x " + items + " items");
        final AtomicInteger mismatches = new AtomicInteger();
        final AtomicInteger hangs = new AtomicInteger();

        long start = System.currentTimeMillis();
        for (int r = 0; r < rounds; r++) {
            Thread[] ts = new Thread[pairs * 2];
            for (int p = 0; p < pairs; p++) {
                final Box box = new Box();
                final int[] consumed = new int[1];      // sum of ids the consumer saw
                final int[] produced = new int[1];      // sum of ids produced
                Thread prod = new Thread(() -> {
                    try {
                        for (int i = 0; i < items; i++) {
                            for (int g = 0; g < 4; g++) { int[] junk = new int[16]; junk[0]=g; }
                            Payload pl = new Payload(i + 1);
                            produced[0] += pl.id;
                            box.put(pl);
                        }
                        box.put(null); // poison pill
                    } catch (InterruptedException ignored) {}
                });
                Thread cons = new Thread(() -> {
                    try {
                        while (true) {
                            Object o = box.take();
                            if (o == null) break;
                            // verify the payload survived GC intact (id == filler[0])
                            Payload pl = (Payload) o;
                            if (pl.filler[0] != pl.id) mismatches.incrementAndGet();
                            consumed[0] += pl.id;
                        }
                        if (consumed[0] != produced[0]) mismatches.incrementAndGet();
                    } catch (InterruptedException ignored) {}
                });
                ts[p*2] = prod; ts[p*2+1] = cons;
            }
            for (Thread t : ts) t.start();
            for (Thread t : ts) {
                t.join(10_000);
                if (t.isAlive()) { hangs.incrementAndGet(); break; }
            }
            if (hangs.get() > 0) { System.out.println("   *** HANG in round " + r + " (lost notify?) ***"); break; }
        }
        long ms = System.currentTimeMillis() - start;
        int m = mismatches.get(), h = hangs.get();
        System.out.println("[MONITORCHURN] done in " + ms + "ms : mismatches=" + m + " hangs=" + h);
        boolean ok = (m == 0 && h == 0);
        System.out.println("[MONITORCHURN] " + (ok ? "OK" : "FAIL"));
        System.exit(ok ? 0 : 1);
    }
}
