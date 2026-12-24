/** Field bytecodes once they have been rewritten to their typed forms: values, nulls, branches, threads, collections. */
public class TestFastFields {
    byte b; boolean z; char c; short s; int i; float f; long l; double d; Object o; TestFastFields next;
    volatile int vi; volatile long vl; volatile Object vo;

    static long digest;
    static void mix(long v) { digest = digest * 31 + v; }

    /** Every type, read and written through `this`; run often enough to be rewritten, then with extreme values. */
    long all(int k) {
        b = (byte) (k * 77); z = (k & 1) != 0; c = (char) (k * 7919); s = (short) (k * 7919); i = k * 0x9E3779B9;
        f = k * -0.5f; l = k * 0x9E3779B97F4A7C15L; d = k * -1e300; o = (k % 3 == 0) ? null : this;
        vi = -k; vl = -(long) k << 33; vo = o;
        return b + 3L * (z ? 1 : 0) + 5L * c + 7L * s + 11L * i + 13L * Float.floatToRawIntBits(f) + 17 * l
            + 19 * Double.doubleToRawLongBits(d) + (o == this ? 23 : 0) + 29L * vi + 31 * vl + (vo == null ? 37 : 0);
    }

    // aload_0 is an argument here, so the paired bytecode meets null.
    static int geti(TestFastFields t) { return t.i; }
    static float getf(TestFastFields t) { return t.f; }
    static Object geto(TestFastFields t) { return t.o; }
    static long getl(TestFastFields t) { return t.l; }
    static byte getb(TestFastFields t) { return t.b; }
    static int second(TestFastFields t, TestFastFields u) { return u.i + t.i; }
    static void puti(TestFastFields t, int v) { t.i = v; }
    static void puto(TestFastFields t, Object v) { t.o = v; }
    static void putl(TestFastFields t, long v) { t.l = v; }
    static void putz(TestFastFields t, boolean v) { t.z = v; }
    static int chain(TestFastFields t) {
        return t.next
            .next
            .i;
    }
    /** The getfield after the conditional is a branch target; the aload_0 before it is not next to it on one path. */
    static int branch(TestFastFields t, TestFastFields u, boolean first) { return (first ? t : u).i + (first ? u : t).i; }
    static int loop(TestFastFields t) { int n = 0; while (t != null) { n += t.i; t = t.next; } return n; }

    interface Op { void run(); }
    static void npe(String name, Op op) {
        try { op.run(); System.out.println(name + " no exception"); }
        catch (NullPointerException e) {
            StackTraceElement t = e.getStackTrace()[0];
            System.out.println(name + " " + t.getMethodName() + ":" + t.getLineNumber());
        }
    }

    static void nulls() {
        TestFastFields t = new TestFastFields(), one = new TestFastFields();
        t.next = one;
        npe("first geti", () -> geti(null));
        for (int k = 0; k < 50; k++) {
            t.i = k; mix(geti(t)); mix((long) getf(t)); mix(geto(t) == null ? 1 : 2); mix(getl(t)); mix(getb(t));
            mix(second(t, one)); puti(t, k + 1); puto(t, t); putl(t, k); putz(t, true); mix(branch(t, one, (k & 1) == 0)); mix(loop(t));
        }
        npe("geti", () -> geti(null)); npe("getf", () -> getf(null)); npe("geto", () -> geto(null));
        npe("getl", () -> getl(null)); npe("getb", () -> getb(null)); npe("second", () -> second(null, one));
        npe("puti", () -> puti(null, 1)); npe("puto", () -> puto(null, "")); npe("putl", () -> putl(null, 1));
        npe("putz", () -> putz(null, true)); npe("chain", () -> chain(t)); npe("branch", () -> branch(t, null, true));
        npe("branch2", () -> branch(null, t, true));
        mix(geti(t) + loop(t));
    }

    static class Sub extends TestFastFields { int i = 1000; long own() { return this.i + super.i * 3L; } }

    /** Threads run (and rewrite) the same fresh methods at once. */
    static class Race { int a; long w; Object r; short q; int sum;
        void step(int k) { a = k; w = (long) k << 32 | k; q = (short) k; r = this; sum += a + (int) w + (int) (w >> 32) + q + (r == this ? 1 : 0); } }
    static void threads() throws Exception {
        Thread[] ts = new Thread[8]; Race[] rs = new Race[ts.length];
        for (int k = 0; k < ts.length; k++) {
            Race r = rs[k] = new Race();
            ts[k] = new Thread(() -> { for (int j = 0; j < 20000; j++) r.step(j & 0x3fff); });
        }
        for (Thread t : ts) t.start();
        for (Thread t : ts) t.join();
        for (Race r : rs) { mix(r.sum); if (r.sum != rs[0].sum) System.out.println("race differs"); }
        System.out.println("threads " + rs[0].sum);
    }

    /** Collections stop in methods already rewritten: their maps come from the original bytecodes. */
    TestFastFields grow(int depth) {
        TestFastFields t = new TestFastFields();
        t.o = this.o; t.next = this.next; t.i = this.i + depth;
        byte[] junk = new byte[512];
        return depth == 0 ? t : (this.o == null ? t : t.grow(depth - 1));
    }
    static void collections() {
        TestFastFields t = new TestFastFields(); t.o = "tag"; t.next = t;
        int sum = 0;
        for (int k = 0; k < 4000; k++) {
            TestFastFields g = t.grow(20);
            if (g.next != t || !"tag".equals(g.o)) { System.out.println("lost at " + k); return; }
            sum += g.i; if (k % 1000 == 0) System.gc();
        }
        mix(sum); System.out.println("collections " + sum);
    }

    public static int run() throws Exception {
        digest = 0;
        TestFastFields t = new TestFastFields();
        for (int k = 0; k < 300; k++) mix(t.all(k * 12345));
        System.out.println("all " + digest);
        nulls();
        Sub sub = new Sub(); ((TestFastFields) sub).i = 7;
        for (int k = 0; k < 3; k++) mix(sub.own() + geti(sub));
        System.out.println("nulls " + digest);
        threads();
        collections();
        return (int) (digest ^ digest >>> 32);
    }
    public static void main(String[] a) throws Exception { System.out.println("digest " + run()); }
}
