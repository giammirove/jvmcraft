/** Synchronized methods returning each type, and the dup forms with an int or reference on top. */
public class TestSyncReturns {
    int count; int[] ints = new int[4]; long[] longs = new long[4]; double[] doubles = new double[4];
    float[] floats = new float[4]; Object[] refs = new Object[4]; static int shared; long wide;

    synchronized int i(int a) { return a + 1; }
    synchronized long l(long a) { return a * 3; }
    synchronized float f(float a) { return a / 2; }
    synchronized double d(double a) { return a / 3; }
    synchronized Object r(Object a) { return a; }
    synchronized void v() { count++; }
    static synchronized int s(int a) { shared += a; return shared; }
    synchronized int nested(int n) { return n == 0 ? held() : nested(n - 1) + i(n); }
    synchronized int thrower(int a) { if (a % 3 == 0) throw new IllegalStateException("t" + a); return a; }
    synchronized int mixed(Object o) { synchronized (o) { return i(5); } }
    int held() { return Thread.holdsLock(this) ? 1000 : 0; }

    void returns() {
        long sum = 0; double ds = 0;
        for (int k = 0; k < 20000; k++) {
            sum += i(k) + l(k) + s(1); ds += f(k) + d(k); v();
            if (r(this) != this) System.out.println("bad ref");
            try { sum += thrower(k); } catch (IllegalStateException e) { sum += e.getMessage().length(); }
            sum += mixed(refs) + mixed(this);
            if (Thread.holdsLock(this) || Thread.holdsLock(refs) || Thread.holdsLock(TestSyncReturns.class)) System.out.println("still held " + k);
        }
        System.out.println(sum + " " + ds + " " + count + " " + shared + " " + nested(30));
        System.out.println("held after " + (held() != 0));
    }

    void dups() {
        for (int k = 0; k < 4000; k++) {
            int j = k & 3;
            ints[j] += k; ints[j]++; int old = ints[j]--; longs[j] += old; longs[j] <<= 1; longs[j] ^= k;
            doubles[j] -= k * 0.5; floats[j] *= 1.5f; floats[j] += j;
            if (floats[j] > 1e6f) floats[j] = 1;
            int x = ints[j] = ints[3 - j] = k * 7;                // dup_x2
            int y = count += x; int z = ++count; int w = count--; // dup_x1
            Object o = refs[j] = refs[(j + 1) & 3] = Integer.valueOf(z);
            long q = wide += y; wide = q ^ w ^ o.hashCode();
        }
        for (int j = 0; j < 4; j++) System.out.println(ints[j] + " " + longs[j] + " " + doubles[j] + " " + floats[j] + " " + refs[j]);
        System.out.println(count + " " + wide);
        try { int[] n = null; n[1] += 2; } catch (NullPointerException e) { System.out.println("npe"); }
        try { ints[ints.length] += 2; } catch (ArrayIndexOutOfBoundsException e) { System.out.println(e.getMessage()); }
    }

    static void contended() throws Exception {
        TestSyncReturns t = new TestSyncReturns();
        Thread[] ts = new Thread[4];
        for (int n = 0; n < ts.length; n++) { ts[n] = new Thread(() -> { for (int k = 0; k < 50000; k++) { t.v(); s(1); } }); ts[n].start(); }
        for (Thread x : ts) x.join();
        System.out.println("contended " + t.count + " " + shared);
    }

    public static void main(String[] a) throws Exception {
        TestSyncReturns t = new TestSyncReturns();
        t.returns(); t.dups(); contended();
    }
}
