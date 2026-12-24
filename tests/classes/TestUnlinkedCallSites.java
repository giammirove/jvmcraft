import java.util.function.*;

/** Call sites of invokedynamic that compiled code reaches before they are linked. */
public class TestUnlinkedCallSites {
    interface Six { String of(int a, long b, double c, float d, Object e, String f); }

    static int hot(int n) { int s = 0; for (int i = 0; i < n; i++) s += i % 7; return s; }

    // The loop is compiled while what follows was never run.
    static String afterLoop(int n, String name) {
        long sum = 0;
        for (int i = 0; i < n; i++) sum += i ^ 3;
        String first = name + ":" + sum;
        Supplier<String> later = () -> first + "/" + sum(name.length());
        for (int i = 0; i < n; i++) sum -= i & 5;
        return later.get() + "/" + sum;
    }
    static int sum(int k) { return k * 31; }

    static String kinds(int n) {
        int i = hot(n); long l = i * 3L; double d = i / 4.0; float f = i / 8f; char c = 'x'; byte b = (byte) i; short s = (short) i; boolean z = i > 5;
        Six six = (p, q, r, t, u, v) -> p + "," + q + "," + r + "," + t + "," + u + "," + v;
        String all = i + " " + l + " " + d + " " + f + " " + c + " " + b + " " + s + " " + z + " " + null + " " + new int[0].length;
        return all + " | " + six.of(i, l, d, f, "obj", all.substring(0, 3));
    }

    // Live references across the linking, which allocates.
    static String keepsReferences(int n) {
        Object[] kept = new Object[64];
        for (int i = 0; i < n; i++) kept[i & 63] = new int[] { i };
        IntFunction<String> f = i -> "k" + ((int[]) kept[i])[0];
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < 64; i += 9) out.append(f.apply(i)).append(' ');
        return out.toString();
    }

    static Runnable thrower(int n) { hot(n); return () -> { throw new IllegalStateException("from " + n); }; }
    static String inTry(int n) {
        String where = "before";
        try {
            for (int i = 0; i < n; i++) if (i == n - 1) where = "loop";
            Runnable r = thrower(n);
            where = where + "+made";
            r.run();
            return "not reached";
        } catch (IllegalStateException e) { return where + ": " + e.getMessage(); }
        finally { hot(10); }
    }

    static synchronized String locked(int n) {
        hot(n);
        BinaryOperator<Integer> add = Integer::sum;
        return "locked " + add.apply(n, 1);
    }

    public static void main(String[] args) throws Exception {
        for (int round = 0; round < 3; round++) {
            System.out.println(afterLoop(200_000, "round" + round));
            System.out.println(kinds(100_000 + round));
            System.out.println(keepsReferences(150_000 + round));
            System.out.println(inTry(120_000 + round));
            System.out.println(locked(90_000 + round));
        }
        // Several threads link the same site.
        String[] results = new String[8];
        Thread[] threads = new Thread[results.length];
        for (int t = 0; t < threads.length; t++) { int id = t; threads[t] = new Thread(() -> results[id] = shared(80_000)); }
        for (Thread t : threads) t.start();
        for (Thread t : threads) t.join();
        for (String r : results) if (!r.equals(results[0])) System.out.println("differs: " + r);
        System.out.println(results[0]);
    }
    static String shared(int n) { int h = hot(n); Supplier<String> s = () -> "shared " + h; return s.get() + "!" + n; }
}
