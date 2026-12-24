/**
 * Loops that compiled code takes over while they run. Prints the same in any JVM.
 * Arguments: number of threads, most iterations.
 */
public class TestC1Osr {
    interface Shape { double area(); }
    record Square(double side) implements Shape { public double area() { return side * side; } }
    record Circle(double r) implements Shape { public double area() { return 3 * r * r; } }

    int counter;
    static long total;

    static int ints(int n) { int h = 7; for (int i = 0; i < n; i++) h = 31 * h + (i ^ (h >>> 3)); return h; }
    static long longs(int n) { long h = 7, k = 3; for (int i = 0; i < n; i++) { h = 31 * h + i; k ^= h >>> 7; } return h - k; }
    static float floats(int n) { float x = 1.5f; for (int i = 0; i < n; i++) x = x * 0.999f + i % 3; return x; }
    static double doubles(int a, long b, double c, int n) {
        double x = a, y = b;
        for (int i = 0; i < n; i++) { x = x * 0.75 + c; y -= x / (i + 1); }
        return x + y;
    }
    static void nothing(int n) { for (int i = 0; i < n; i++) total += i; }

    static String objects(int n) {
        String s = "";
        Object last = null;
        for (int i = 0; i < n; i++) {
            Integer box = i;
            if (i % 97 == 0) { s = s.length() > 40 ? "" : s + box; last = new int[] { i }; }
        }
        return s + ((int[]) last)[0];
    }

    /** The inner loop is hot first; the outer one gets there from it. */
    static int nested(int n) {
        int sum = 0, untouched = n * 3;
        int[] a = new int[50];
        for (int i = 0; i < n; i++) {
            long scale = i;
            for (int j = 0; j < a.length; j++) { a[j] += scale + j; sum ^= a[j]; }
            for (int j = a.length - 1; j >= 0; j--) sum += a[j] >> 2;
        }
        return sum + untouched;
    }

    synchronized int locked(int n) {
        for (int i = 0; i < n; i++) counter += i & 3;
        if (!Thread.holdsLock(this)) throw new AssertionError("lost the lock");
        return counter;
    }
    static synchronized int lockedClass(int n) {
        int x = 0;
        do { x += n * 3; } while (--n > 0);
        if (!Thread.holdsLock(TestC1Osr.class)) throw new AssertionError("lost the lock");
        return x;
    }
    synchronized void leaves(int n) {
        for (int i = 0; ; i++) if (i == n) throw new IllegalStateException("at " + i);
    }
    int lockedBlock(int n) {
        Object lock = new Object();
        synchronized (lock) {
            for (int i = 0; i < n; i++) synchronized (this) { counter ^= i; }
            if (!Thread.holdsLock(lock)) throw new AssertionError("lost the lock");
        }
        if (Thread.holdsLock(lock)) throw new AssertionError("still locked");
        return counter;
    }

    /** A handler inside the loop, one around it, and a value for each. */
    static int handlers(int n) {
        int caught = 0, i = 0;
        int[] a = new int[10];
        try {
            for (; i < n; i++) {
                int before = caught;
                try {
                    a[i % 11]++;
                    if (i % 7 == 0) Integer.parseInt("x" + i);
                } catch (ArrayIndexOutOfBoundsException e) {
                    caught = before + 1;
                } catch (NumberFormatException e) {
                    caught = before + e.getMessage().length();
                }
            }
            a[n] = 1;
        } catch (RuntimeException e) {
            return caught * 1000 + i + e.getMessage().length();
        }
        return -1;
    }

    static double calls(int n) {
        Shape[] shapes = { new Square(2), new Circle(1), new Square(0.5) };
        double sum = 0;
        for (int i = 0; i < n; i++) sum += shapes[i % 3].area() + Math.floorMod(-i, 7);
        return sum;
    }

    /** `x` is a reference, then an int in the same slot; a dead one is in the loop. */
    static int reused(int n) {
        int r = 0;
        { Object x = "abc"; r += x.hashCode(); }
        { int x = 5; for (int i = 0; i < n; i++) { x += i; r ^= x; } }
        { String x = "d"; for (int i = 0; i < n; i++) { if (i % 1000 == 0) x = "e" + i; r += x.length(); } }
        return r;
    }

    static int switches(int n) {
        int state = 0, r = 0;
        while (n-- > 0) {
            switch (state) {
                case 0: state = n % 3; break;
                case 1: r += 2; state = 0; continue;
                default: r ^= n; state = 1;
            }
            r += state;
        }
        return r;
    }

    static int digest(int n) {
        TestC1Osr t = new TestC1Osr();
        nothing(n);
        int h = ints(n) + 31 * Long.hashCode(longs(n)) + Float.hashCode(floats(n)) + Double.hashCode(doubles(3, 1L << 40, 0.1, n));
        h = 31 * h + Long.hashCode(total) + objects(n).hashCode();
        h = 31 * h + nested(n / 50) + t.locked(n) + lockedClass(n) + t.lockedBlock(n);
        try { t.leaves(n); } catch (IllegalStateException e) { h += e.getMessage().length(); }
        return 31 * h + handlers(n) + Double.hashCode(calls(n)) + reused(n) + switches(n) + (Thread.holdsLock(t) ? 1 : 0);
    }

    static void run(int n) {
        System.out.println(ints(n) + " " + longs(n) + " " + floats(n) + " " + doubles(3, 1L << 40, 0.1, n));
        nothing(n);
        System.out.println(total + " " + objects(n) + " " + nested(n / 50));
        TestC1Osr t = new TestC1Osr();
        System.out.println(t.locked(n) + " " + lockedClass(n) + " " + t.lockedBlock(n));
        try { t.leaves(n); } catch (IllegalStateException e) { System.out.println(e.getMessage() + " " + Thread.holdsLock(t)); }
        System.out.println(handlers(n) + " " + calls(n) + " " + reused(n) + " " + switches(n));
    }

    public static void main(String[] args) throws Exception {
        int threads = args.length > 0 ? Integer.parseInt(args[0]) : 1;
        int most = args.length > 1 ? Integer.parseInt(args[1]) : 200_000;
        for (int n : new int[] { 100, Math.min(3000, most), most }) run(n);
        System.out.println(digest(most));
        Thread[] all = new Thread[threads - 1];
        int[] results = new int[all.length];
        for (int i = 0; i < all.length; i++) {
            int id = i;
            (all[i] = new Thread(() -> results[id] = nested(4000) ^ reused(100_000) ^ handlers(20_000))).start();
        }
        for (Thread t : all) t.join();
        for (int r : results) if (r != results[0]) throw new AssertionError("threads differ");
        System.out.println("done");
    }
}
