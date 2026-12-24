/**
 * Exceptions that take different ways from the same call: compiled code remembers where
 * those of a class went on from there.
 */
public class TestC1Exceptions {
    static class First extends RuntimeException { First(String s) { super(s, null, false, false); } }
    static class Second extends First { Second(String s) { super(s); } }
    static class Third extends RuntimeException { Third(String s) { super(s, null, false, false); } }
    static class Fourth extends Error { Fourth(String s) { super(s, null, false, false); } }
    /** Nothing uses it but a handler that is reached late. */
    static class Rare extends RuntimeException { Rare() { super("rare", null, false, false); } }

    static final Throwable[] REUSED = { new First("1"), new Second("2"), new Third("3"), new Fourth("4") };
    static int depth;

    @SuppressWarnings("unchecked")
    static <T extends Throwable> void raise(Throwable t) throws T { throw (T) t; }

    static void thrower(int kind) {
        switch (kind) {
            case 0: case 1: case 2: case 3: TestC1Exceptions.<RuntimeException>raise(REUSED[kind]);
            case 4: throw new First("new");
            case 5: throw new Rare();
            case 6: Object o = "text"; Integer i = (Integer) o; depth += i;
            case 7: int[] two = new int[2]; depth += two[kind];
            default:
        }
    }

    /** One call, several handlers. */
    static int select(int kind) {
        try { thrower(kind); return 1; }
        catch (Second e) { return 2 + e.getMessage().length(); }
        catch (First e) { return 5 + e.getMessage().length(); }
        catch (Third e) { return 11; }
        catch (ClassCastException | IndexOutOfBoundsException e) { return e instanceof ClassCastException ? 17 : 19; }
    }

    /** What it doesn't handle leaves it. */
    static int outer(int kind) {
        try { return select(kind); }
        catch (Rare e) { return 101; }
        catch (Error e) { return 103; }
    }

    /** Through several frames, and out of a finally block that throws another one. */
    static int nested(int kind, int levels) {
        if (levels == 0) { thrower(kind); return 0; }
        try { return nested(kind, levels - 1) + 1; }
        finally { depth++; if (kind == 2 && levels == 2) thrower(0); }
    }

    static int nested(int kind) {
        try { return nested(kind, 4); }
        catch (First e) { return 7 + e.getMessage().length(); }
        catch (Throwable e) { return 31; }
    }

    int locked;
    /** The lock is released on the way, each time. */
    synchronized int locked(int kind) { locked++; thrower(kind); return locked; }

    static int release(TestC1Exceptions lock, int kind) {
        int r;
        try { r = lock.locked(kind) & 7; }
        catch (First | Third e) { r = 41; }
        catch (Throwable e) { r = 43; }
        if (Thread.holdsLock(lock)) throw new AssertionError("still locked");
        synchronized (lock) {
            try { thrower(kind); }
            catch (Third e) { r += 47; }
            catch (Throwable e) { r += Thread.holdsLock(lock) ? 53 : 1000; }
        }
        return r;
    }

    /** The same object from calls next to each other. */
    static int sites(int kind) {
        int r = 0;
        try { thrower(kind); r++; } catch (Throwable e) { r += 3; }
        try { thrower(kind); r++; } catch (Throwable e) { r += 9; }
        try { thrower(9); r++; } catch (Throwable e) { r += 27; }
        try { thrower(kind); r++; } catch (Throwable e) { r += 81; }
        return r;
    }

    static long digest(int n) {
        TestC1Exceptions lock = new TestC1Exceptions();
        long h = 0;
        for (int i = 0; i < n; i++) {
            int kind = i < n / 2 ? i % 4 : i % 9;
            h = h * 31 + outer(kind) + 7 * nested(kind) + 13 * release(lock, kind) + 17 * sites(kind);
        }
        return h * 31 + depth + lock.locked;
    }

    /** Several threads fill the caches of the same code. */
    static long threads(int n) throws InterruptedException {
        long[] r = new long[4];
        Thread[] threads = new Thread[r.length];
        for (int t = 0; t < threads.length; t++) {
            int id = t;
            threads[t] = new Thread(() -> { for (int i = 0; i < n; i++) r[id] = r[id] * 31 + outer((i + id) % 9) + sites(i % 9); });
            threads[t].start();
        }
        long h = 0;
        for (int t = 0; t < threads.length; t++) { threads[t].join(); h = h * 31 + r[t]; }
        return h;
    }

    public static void main(String[] args) throws InterruptedException {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 40000;
        System.out.println(threads(n));
        System.out.println(digest(n));
        depth = 0;
        System.out.println(digest(n));
    }
}
