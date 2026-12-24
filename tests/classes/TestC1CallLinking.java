import java.lang.invoke.MethodHandles;
import java.util.concurrent.atomic.AtomicInteger;

/** Threads that link the same new calls at the same time, while classes load that prove code wrong. */
public class TestC1CallLinking {
    interface Shape { int area(int i); default int twice(int i) { return area(i) * 2; } }
    static class Base implements Shape {
        public int area(int i) { return i + 1; }
        int virtual(int i, long a, double b) { return (int) (i * 3 + a + b); }
    }
    static class Other implements Shape { public int area(int i) { return i ^ 5; } }
    // Loaded one after the other, while the calls run.
    static class Sub0 extends Base { int virtual(int i, long a, double b) { return i - 1; } }
    static class Sub1 extends Base { public int area(int i) { return i * 7; } }
    static class Sub2 extends Sub1 { int virtual(int i, long a, double b) { return i * 9 + (int) b; } }
    static class Sub3 extends Sub2 { public int area(int i) { return -i; } public int twice(int i) { return i; } }

    interface Site { long run(Shape s, Base b, int n); }
    /** Each round has a copy of its own of this class. */
    static class Calls implements Site {
        public long run(Shape s, Base b, int n) {
            long h = 0;
            for (int i = 0; i < n; i++) h = h * 31 + step(s, b, i);
            return h;
        }
        static int step(Shape s, Base b, int i) {
            int r = s.area(i) + b.virtual(i, 1L << (i & 15), i * 0.5) + s.twice(i) + many(i, 2, 3, 4, 5, 6, 7L, 8f, 9.0);
            try { r += b.area(i) + fail(i); } catch (IllegalStateException e) { r += 11; }
            return r;
        }
        static int many(int a, int b, int c, int d, int e, int f, long g, float h, double i) {
            int r = 0;
            for (int k = 0; k < 2; k++) r += a - b * c + d - e * f + (int) g + (int) (h * i) + k;
            return r;
        }
        static int fail(int i) { if (i % 100 == 7) throw new IllegalStateException(); return i & 3; }
    }

    static final int THREADS = 4;

    static Base base(int round) {
        return switch (round) { case 5 -> new Sub0(); case 9 -> new Sub1(); case 13 -> new Sub2(); case 17 -> new Sub3(); default -> new Base(); };
    }

    /** `code`: the class file of Calls. */
    public static long digest(int rounds, int n, byte[] code) throws Exception {
        Site[] sites = new Site[rounds];
        for (int r = 0; r < rounds; r++) {
            sites[r] = (Site) MethodHandles.lookup().defineHiddenClass(code, true).lookupClass().getDeclaredConstructor().newInstance();
        }
        long[][] results = new long[THREADS][rounds];
        AtomicInteger ready = new AtomicInteger();
        Thread[] threads = new Thread[THREADS];
        for (int t = 0; t < THREADS; t++) {
            int id = t;
            threads[t] = new Thread(() -> {
                for (int r = 0; r < rounds; r++) {
                    ready.incrementAndGet();
                    while (ready.get() < (r + 1) * THREADS) Thread.onSpinWait();
                    Base b = new Base();
                    long h = sites[r].run(b, b, n);
                    // One thread brings a new class while the others go on with the old one.
                    Base next = id == 0 ? base(r) : b;
                    h = h * 31 + sites[r].run(next, next, n);
                    h = h * 31 + sites[r].run((r + id) % 3 == 0 ? new Other() : next, next, n);
                    results[id][r] = h;
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) t.join();
        long h = 0;
        for (long[] of : results) for (long r : of) h = h * 31 + r;
        return h;
    }

    public static void main(String[] args) throws Exception {
        int rounds = args.length > 0 ? Integer.parseInt(args[0]) : 40;
        byte[] code;
        try (var in = TestC1CallLinking.class.getResourceAsStream("TestC1CallLinking$Calls.class")) { code = in.readAllBytes(); }
        System.out.println(digest(rounds, 700, code));
        System.out.println(digest(20, 40, code));
    }
}
