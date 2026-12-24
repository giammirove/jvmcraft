package jcstress;

import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Minimal jcstress-style concurrency stress harness for JVMCraft.
 *
 * The real openjdk/jcstress can't boot here (it forks subprocesses via
 * ProcessBuilder — unsupported in our headless VM — and uses CPU affinity +
 * annotation-generated runners). So this reproduces the *shape* of the canonical
 * tests: two Actor threads mutate shared state with no synchronization; a Result
 * captures what each observed; we run millions of iterations and tally the
 * outcome set. Unlike Mauve/TCK this is NOT oracle-diffed — a concurrency test's
 * output is a distribution, not a value. It is a BUG FINDER: we flag
 *   FORBIDDEN  — an outcome impossible under ANY legal interleaving (a real data
 *                race corrupting our heap: e.g. a torn long, a value neither
 *                actor could have produced);
 *   HANG       — the iteration never completed (deadlock — the worldgen-livelock
 *                family);
 *   CRASH      — surfaced to the caller as a thrown Throwable.
 * "INTERESTING" (legal-but-reveals-reordering) outcomes are reported, not failed.
 *
 * Usage: MicroStress [iterations] [testName|all]
 */
public class MicroStress {

    static final int DEFAULT_ITERS = 200_000;

    public static void main(String[] args) throws Exception {
        int iters = args.length > 0 ? Integer.parseInt(args[0]) : DEFAULT_ITERS;
        String which = args.length > 1 ? args[1] : "all";
        int failures = 0;
        for (Test t : TESTS) {
            if (!which.equals("all") && !t.name().equals(which)) continue;
            failures += run(t, iters) ? 0 : 1;
        }
        System.out.println("[MICROSTRESS] " + failures + " failing test(s)");
        System.exit(failures == 0 ? 0 : 1);
    }

    // ---- a Test = a pair of actor bodies over a fresh State, + a verdict ----
    interface Test {
        String name();
        Object newState();
        void actor1(Object s);
        void actor2(Object s);
        long observe(Object s);          // pack the observed result into a long key
        Verdict classify(long key);      // ACCEPTABLE / INTERESTING / FORBIDDEN
        String render(long key);         // human-readable outcome
    }
    enum Verdict { ACCEPTABLE, INTERESTING, FORBIDDEN }

    static boolean run(Test t, int iters) {
        Map<Long, long[]> hist = new HashMap<>(); // key -> [count, verdictOrdinal]
        boolean forbidden = false, hung = false;
        Throwable crash = null;
        long start = System.currentTimeMillis();
        try {
            for (int i = 0; i < iters; i++) {
                final Object s = t.newState();
                final Throwable[] err = new Throwable[2];
                Thread a = new Thread(() -> { try { t.actor1(s); } catch (Throwable e) { err[0]=e; } });
                Thread b = new Thread(() -> { try { t.actor2(s); } catch (Throwable e) { err[1]=e; } });
                a.start(); b.start();
                a.join(5000); b.join(5000);
                if (a.isAlive() || b.isAlive()) { hung = true; break; }
                if (err[0] != null) { crash = err[0]; break; }
                if (err[1] != null) { crash = err[1]; break; }
                long key = t.observe(s);
                Verdict v = t.classify(key);
                long[] cell = hist.get(key);
                if (cell == null) { cell = new long[]{0, v.ordinal()}; hist.put(key, cell); }
                cell[0]++;
                if (v == Verdict.FORBIDDEN) forbidden = true;
            }
        } catch (Throwable e) { crash = e; }
        long ms = System.currentTimeMillis() - start;

        boolean ok = !forbidden && !hung && crash == null;
        System.out.println("=== " + t.name() + " : " + (ok ? "OK" : "FAIL")
            + " (" + iters + " iters, " + ms + "ms) ===");
        for (Map.Entry<Long, long[]> e : hist.entrySet()) {
            Verdict v = Verdict.values()[(int) e.getValue()[1]];
            System.out.println("   " + t.render(e.getKey()) + " : " + e.getValue()[0] + "  [" + v + "]");
        }
        if (hung)  System.out.println("   *** HANG: an iteration's actors did not finish within 5s (deadlock) ***");
        if (crash != null) System.out.println("   *** CRASH: " + crash + " ***");
        return ok;
    }

    // small base supplying a default render(); each test overrides as needed
    static abstract class Base implements Test {
        public String render(long key) { return "(" + key + ")"; }
    }

    // =====================================================================
    // Test 1 — Dekker-style reordering: the classic (0,0) probe.
    //   a1: x=1; r1=y;   a2: y=1; r2=x;   observe (r1,r2)
    //   (0,0) is legal-but-INTERESTING (reveals StoreLoad reordering); all
    //   others ACCEPTABLE. Nothing FORBIDDEN — this just characterizes ordering.
    // =====================================================================
    static class Dekker extends Base {
        static class S { int x, y, r1, r2; }
        public String name() { return "Dekker"; }
        public Object newState() { return new S(); }
        public void actor1(Object o) { S s=(S)o; s.x=1; s.r1=s.y; }
        public void actor2(Object o) { S s=(S)o; s.y=1; s.r2=s.x; }
        public long observe(Object o) { S s=(S)o; return (((long)s.r1)<<1)|s.r2; }
        public Verdict classify(long k) { return k==0 ? Verdict.INTERESTING : Verdict.ACCEPTABLE; }
        public String render(long k){ return "(r1="+(k>>1)+",r2="+(k&1)+")"; }
    }

    // =====================================================================
    // Test 2 — long tearing: a1 writes 0 or -1 to a plain (non-volatile) long;
    //   a2 reads it. Under a correct 64-bit impl the only reads are 0 or -1.
    //   Any OTHER value = a torn 32+32 read → FORBIDDEN (real corruption).
    // =====================================================================
    static class LongTear extends Base {
        static class S { long v; int r; long read; }
        public String name() { return "LongTear"; }
        public Object newState() { S s=new S(); s.v=0; return s; }
        public void actor1(Object o){ S s=(S)o; s.v = 0xFFFFFFFFFFFFFFFFL; }
        public void actor2(Object o){ S s=(S)o; s.read = s.v; }
        public long observe(Object o){ return ((S)o).read; }
        public Verdict classify(long k){ return (k==0 || k==-1L) ? Verdict.ACCEPTABLE : Verdict.FORBIDDEN; }
        public String render(long k){ return "read=0x"+Long.toHexString(k); }
    }

    // =====================================================================
    // Test 3 — atomicity of AtomicLong under contention: both actors add a
    //   distinct large value; the final must be exactly the sum (no lost update).
    //   Any other total = FORBIDDEN. (Exercises the CAS the ticking uses.)
    // =====================================================================
    static class AtomicSum extends Base {
        static class S { final AtomicLong a = new AtomicLong(); }
        static final long N = 1000;
        public String name() { return "AtomicSum"; }
        public Object newState() { return new S(); }
        public void actor1(Object o){ S s=(S)o; for(int i=0;i<N;i++) s.a.addAndGet(1); }
        public void actor2(Object o){ S s=(S)o; for(int i=0;i<N;i++) s.a.addAndGet(1_000_000); }
        public long observe(Object o){ return ((S)o).a.get(); }
        public Verdict classify(long k){ return k==(N + N*1_000_000) ? Verdict.ACCEPTABLE : Verdict.FORBIDDEN; }
        public String render(long k){ return "sum="+k; }
    }

    // =====================================================================
    // Test 4 — safepoint under allocation (the GC-stress one that matters most
    //   here): a1 allocates garbage in a tight loop (forcing GC safepoints);
    //   a2 publishes an object into a shared ref and a1 reads it back. If the
    //   copying GC moves the object across a safepoint without updating the
    //   shared ref, a2 reads a stale/wild pointer → CRASH or a mismatched
    //   identity → FORBIDDEN. Under mark-sweep (no move) it's always ACCEPTABLE;
    //   the value is that it EXERCISES the safepoint+GC path under contention.
    // =====================================================================
    static class SafepointAlloc extends Base {
        static class Payload { final int tag; Payload(int t){ tag=t; } }
        static class S { volatile Payload pub; int seen; }
        public String name() { return "SafepointAlloc"; }
        public Object newState() { return new S(); }
        public void actor1(Object o){ S s=(S)o;
            for (int i=0;i<2000;i++){ Object junk = new int[8]; if (junk.hashCode()==0) s.seen=-999; }
            Payload p = s.pub; if (p != null) s.seen = p.tag;
        }
        public void actor2(Object o){ S s=(S)o; s.pub = new Payload(42); }
        public long observe(Object o){ return ((S)o).seen; }
        public Verdict classify(long k){ return (k==0 || k==42) ? Verdict.ACCEPTABLE : Verdict.FORBIDDEN; }
        public String render(long k){ return "seen="+k; }
    }

    static final Test[] TESTS = { new Dekker(), new LongTear(), new AtomicSum(), new SafepointAlloc() };
}
