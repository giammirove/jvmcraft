/** Locks that C2 does without: of objects that nobody else sees, and between two of the same object. */
public class TestC2Locks {
    static final Object LOCK = new Object();
    static int shared;
    static Object published;
    static boolean held;
    static int rare = -1;

    static class Counter {
        int n;
        synchronized int next(int by) { n += by; if (by == rare) { held = Thread.holdsLock(this); published = this; } return n; }
        synchronized int twice(int by) { return next(by) + next(by); }
        synchronized void fail(int by) { n++; if (by == rare) throw new IllegalStateException("fail " + n); }
    }

    /** The interpreter goes on in a synchronized method whose object isn't there. */
    static int inMethod(int i) {
        Counter c = new Counter();
        return c.next(i) + c.next(i + 1) + c.twice(i);
    }
    /** And in blocks, one of them twice. */
    static int inBlocks(int i) {
        Counter a = new Counter(), b = new Counter();
        synchronized (a) {
            a.n = i;
            synchronized (b) {
                b.n = i + 1;
                synchronized (a) {
                    a.n++;
                    if (i == rare) { held = Thread.holdsLock(a) && Thread.holdsLock(b); published = a; }
                }
                if (i == rare) held &= Thread.holdsLock(a);
            }
            if (i == rare) held &= Thread.holdsLock(a) && !Thread.holdsLock(b);
        }
        if (i == rare) held &= !Thread.holdsLock(a);
        return a.n * 3 + b.n;
    }
    /** An exception leaves the method that has locked it. */
    static int thrown(int i) {
        Counter c = new Counter();
        try { c.fail(i); c.fail(i + 1); } catch (IllegalStateException e) { published = c; held = !Thread.holdsLock(c); return e.getMessage().length() + c.n; }
        return c.n;
    }
    /** Another one is really locked inside. */
    static int mixed(int i) {
        Counter c = new Counter();
        synchronized (c) {
            synchronized (LOCK) {
                shared++;
                if (i == rare) { held = Thread.holdsLock(c) && Thread.holdsLock(LOCK); published = c; }
                c.n = shared;
            }
        }
        return c.n;
    }

    /** Locked in each iteration, again and again. */
    static long coarse(int n, int seed) {
        long r = 0;
        for (int i = 0; i < n; i++) synchronized (LOCK) { r += i ^ seed; shared++; if (i == rare) held = Thread.holdsLock(LOCK); }
        return r;
    }
    static int branches(int i) {
        int r = 0;
        synchronized (LOCK) { r += shared & 1; }
        if ((i & 1) == 0) { synchronized (LOCK) { r += i; } } else { synchronized (LOCK) { r -= i; } }
        synchronized (LOCK) { r ^= i; if (i == rare) held = Thread.holdsLock(LOCK); }
        return r;
    }
    static int exceptions(int[] a, int i) {
        int r = 0;
        try {
            synchronized (LOCK) { r += a[i]; }
            synchronized (LOCK) { r += a[i + 1]; }
        } catch (ArrayIndexOutOfBoundsException e) { r = -1; }
        return Thread.holdsLock(LOCK) ? -1000 : r;
    }
    /** The loop is entered while the lock is held. */
    static long longLoop(int n) {
        long r = 0;
        Counter c = new Counter();
        synchronized (LOCK) {
            synchronized (c) {
                for (int i = 0; i < n; i++) { synchronized (c) { c.n += i; } r += c.n & 7; }
                held = Thread.holdsLock(c) && Thread.holdsLock(LOCK);
            }
        }
        return Thread.holdsLock(LOCK) || Thread.holdsLock(c) ? -1 : r;
    }

    /** Whether another thread can lock it. */
    static boolean isFree(Object o) throws InterruptedException {
        if (o == null || Thread.holdsLock(o)) return false;
        boolean[] done = {false};
        Thread t = new Thread(() -> { synchronized (o) { done[0] = true; } });
        t.start();
        t.join(10000);
        return done[0];
    }

    interface Case { long run(int i); }
    static void check(String name, int rounds, Case c) throws InterruptedException {
        long r = 0;
        rare = -1;
        for (int i = 0; i < rounds; i++) r = r * 31 + c.run(i & 63);
        for (int at : new int[] {5, 5, 17}) {
            rare = at;
            held = false;
            published = null;
            r = r * 31 + c.run(at);
            System.out.println(name + " rare " + at + ": held " + held + ", then free " + isFree(published == null ? LOCK : published));
            rare = -1;
            for (int i = 0; i < rounds / 4; i++) r = r * 31 + c.run(i & 63);
        }
        System.out.println(name + " " + r);
    }

    public static void main(String[] args) throws Exception {
        int rounds = args.length > 0 ? Integer.parseInt(args[0]) : 12000;
        check("inMethod", rounds, i -> inMethod(i));
        check("inBlocks", rounds, i -> inBlocks(i));
        check("thrown", rounds, i -> thrown(i));
        shared = 0;
        check("mixed", rounds, i -> mixed(i));
        shared = 0;
        check("coarse", rounds, i -> coarse(70, i));
        check("branches", rounds, i -> branches(i));
        int[] a = new int[60];
        for (int i = 0; i < a.length; i++) a[i] = i * i;
        check("exceptions", rounds, i -> exceptions(a, i));
        System.out.println("longLoop " + longLoop(rounds * 20) + " " + held + " " + longLoop(rounds * 20));

        // Nobody else gets in between.
        shared = 0;
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            int seed = t;
            threads[t] = new Thread(() -> { for (int i = 0; i < rounds / 100; i++) { coarse(100, seed); branches(i); mixed(i); } });
            threads[t].start();
        }
        for (Thread t : threads) t.join();
        System.out.println("shared " + shared + " of " + 4 * (rounds / 100) * 101);
    }
}
