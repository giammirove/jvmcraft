/** Leaf methods with fields, arrays, allocation and type checks, for C1. */
public class TestC1Memory {
    interface Shape {}
    interface Solid extends Shape {}
    static class A { int i; A next; Object o; }
    static class B extends A implements Solid { long l; double d; }
    static class D2 extends B {} static class D3 extends D2 {} static class D4 extends D3 {} static class D5 extends D4 {}
    static class D6 extends D5 {} static class D7 extends D6 {} static class D8 extends D7 {} static class D9 extends D8 {}
    static class Fields {
        boolean z; byte b; char c; short s; int i; long j; float f; double d; Object o;
        volatile int vi; volatile long vj; volatile Object vo; volatile boolean vz;
    }
    static class Big { long a, b, c, d, e, f, g, h, i, j, k, l, m; Object x, y; Big z; }
    static class Empty {}

    static boolean sz; static byte sb; static char sc; static short ss; static int si; static long sj; static float sf;
    static double sd; static Object so; static volatile int svi; static volatile Object svo; static volatile double svd;
    static final String TEXT = "a constant";

    // Fields
    static void putAll(Fields x, boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o) {
        x.z = z; x.b = b; x.c = c; x.s = s; x.i = i; x.j = j; x.f = f; x.d = d; x.o = o;
        x.vi = i + 1; x.vj = j + 1; x.vo = o; x.vz = !z;
    }
    static void putConstants(Fields x) {
        x.z = true; x.b = -3; x.c = 'x'; x.s = -300; x.i = -70000; x.j = 5; x.f = 1.5f; x.d = -2.5; x.o = null;
        x.vi = 9; x.vj = 0x123456789abcL; x.vo = null; x.vz = false;
    }
    static long sumAll(Fields x) {
        return (x.z ? 1 : 0) + x.b * 3L + x.c * 5L + x.s * 7L + x.i * 11L + x.j * 13 + (long) (x.f * 17) + (long) (x.d * 19)
            + (x.o == null ? 0 : 23) + x.vi * 29L + x.vj * 31 + (x.vo != null ? 37 : 0) + (x.vz ? 41 : 0);
    }
    static void putStatics(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o) {
        sz = z; sb = b; sc = c; ss = s; si = i; sj = j; sf = f; sd = d; so = o; svi = i * 2; svo = o; svd = d * 2;
    }
    static void putStaticConstants() { sz = false; sb = 1; sc = 2; ss = 3; si = 4; sj = 0x500000000L; sf = 6; sd = 7; so = null; svi = 8; svo = null; svd = 0; }
    static double sumStatics() {
        return (sz ? 1 : 0) + sb + sc + ss + si + sj + sf + sd + (so == null ? 0 : 100) + svi + (svo == so ? 1000 : 0) + svd;
    }

    // Arrays
    static void fill(boolean[] z, byte[] b, char[] c, short[] s, int[] i, long[] j, float[] f, double[] d, int v) {
        for (int n = 0; n < z.length; n++) {
            z[n] = ((v + n) & 1) != 0; b[n] = (byte) (v * n); c[n] = (char) (v - n); s[n] = (short) (v * 77 + n); i[n] = v ^ n;
            j[n] = (long) v << n; f[n] = v / (n + 1f); d[n] = v * 0.1 + n;
        }
    }
    static double sum(boolean[] z, byte[] b, char[] c, short[] s, int[] i, long[] j, float[] f, double[] d) {
        double r = 0;
        for (int n = z.length - 1; n >= 0; n--) r = r * 0.5 + (z[n] ? 3 : 1) + b[n] + c[n] + s[n] + i[n] + j[n] + f[n] + d[n];
        return r;
    }
    static void constantIndex(int[] a, byte[] b, long[] l, Object[] o, Object x) { a[0] = 1; a[3] = a[0] + 6; b[1] = 0; b[2] = 1; b[3] = -128; l[2] = -9; o[1] = x; o[0] = null; }
    static int[][] matrix(int n) {
        int[][] m = new int[n][];
        for (int i = 0; i < n; i++) { int[] row = new int[n]; for (int k = 0; k < n; k++) row[k] = i * k; m[i] = row; }
        return m;
    }
    static long trace(int[][] m) { long t = 0; for (int i = 0; i < m.length; i++) t += m[i][m[i].length - 1 - i]; return t; }

    // Allocation
    static A list(int n) { A head = null; for (int i = 0; i < n; i++) { A a = (i & 1) == 0 ? new A2() : new A3(); a.i = i; a.next = head; head = a; } return head; }
    static class A2 extends A { A2() {} } static class A3 extends A {}
    static int length(Object[] list) { int n = 0; while (list != null) { n++; list = (Object[]) list[0]; } return n; }
    /** Cells of arrays: what a leaf can allocate and link without a constructor. */
    static Object[] cells(int n) { Object[] head = null; for (int i = 0; i < n; i++) { Object[] c = new Object[1 + (i & 3)]; c[0] = head; head = c; } return head; }
    static Object[] survivors(int n, int every) {
        Object[] kept = new Object[n / every + 1]; long[] junk = null;
        for (int i = 0; i < n; i++) { long[] l = new long[i & 63]; if (l.length > 0) l[0] = i; if (i % every == 0) kept[i / every] = l; junk = l; }
        kept[kept.length - 1] = junk;
        return kept;
    }
    static long check(Object[] kept) {
        long s = 0;
        for (int i = 0; i < kept.length; i++) { Object o = kept[i]; if (o instanceof long[]) { long[] l = (long[]) o; s = s * 31 + l.length + (l.length > 0 ? l[0] : 7); } else s += 1000003; }
        return s;
    }
    /** More references than registers, over allocations and a loop. */
    static long manyLive(int n, Object[] in) {
        Object a = in[0], b = in[1], c = in[2], d = in[3], e = in[4], f = in[5], g = in[6], h = in[7];
        Object[] p = new Object[1], q = new Object[2], r = new Object[3], s = new Object[4], t = new Object[5];
        long k = 0;
        for (int i = 0; i < n; i++) {
            Object[] x = new Object[4]; x[0] = a; x[1] = p; x[2] = q; x[3] = b;
            Object y = a; a = b; b = c; c = d; d = e; e = f; f = g; g = h; h = y;
            p = q; q = r; r = s; s = t; t = x;
            k += p.length + t.length * 3;
        }
        in[0] = a; in[1] = b; in[2] = c; in[3] = d; in[4] = e; in[5] = f; in[6] = g; in[7] = h;
        return k + (p[0] == null ? 0 : 1) + (s == t ? 5 : 0);
    }
    static int[] sized(int n) { return new int[n]; }
    static Object kinds(int k, int n) {
        switch (k) {
            case 0: return new boolean[n]; case 1: return new byte[n]; case 2: return new char[n]; case 3: return new short[n]; case 4: return new int[n];
            case 5: return new long[n]; case 6: return new float[n]; case 7: return new double[n]; case 8: return new String[n]; case 9: return new int[n][];
            default: return null;
        }
    }
    static int zeros(long[] a) { int n = 0; for (int i = 0; i < a.length; i++) if (a[i] == 0) n++; return n; }

    // Types
    static A toA(Object o) { return (A) o; }
    static D9 toD9(Object o) { return (D9) o; }
    static D6 toD6(Object o) { return (D6) o; }
    static Shape toShape(Object o) { return (Shape) o; }
    static Object[] toArray(Object o) { return (Object[]) o; }
    static int[] toInts(Object o) { return (int[]) o; }
    static int is(Object o) {
        return (o instanceof A ? 1 : 0) | (o instanceof B ? 2 : 0) | (o instanceof D6 ? 4 : 0) | (o instanceof D9 ? 8 : 0) | (o instanceof Shape ? 16 : 0)
            | (o instanceof Object[] ? 32 : 0) | (o instanceof int[] ? 64 : 0) | (o instanceof Cloneable ? 128 : 0) | (o instanceof Object ? 256 : 0)
            | (o instanceof Shape[] ? 512 : 0) | (o instanceof A[][] ? 1024 : 0) | (o instanceof String ? 2048 : 0);
    }
    static void store(Object[] a, int i, Object v) { a[i] = v; }
    static void storeNull(Object[] a, int i) { a[i] = null; }
    static Object constant(int k) { return k == 0 ? TEXT : k == 1 ? "another" : k == 2 ? (Object) String.class : int[].class; }

    // Exceptions
    static int divide(int x, int y) { return x / y; }
    static int remainder(int x, int y) { return x % y; }
    static long divide(long x, long y) { return x / y; }
    static long remainder(long x, long y) { return x % y; }
    static int unusedDivision(int x, int y) { int z = x / y; return 5; }
    static int byZero(int x) { return x / 0; }
    static int load(int[] a, int i) { return a[i]; }
    static int constantLoad(int[] a) { return a[5]; }
    static int unusedLoad(int[] a, int i) { int x = a[i]; return 1; }
    static int field(A a) { return a.i; }
    static void putField(A a, Object o) { a.o = o; }
    static int arrayLength(Object[] a) { return a.length; }
    static Object thrower(RuntimeException e, int k) { if (k > 3) throw e; return e; }
    static int order(int[] a, int i, int x, int y) {
        si = 1;
        int q = x / y;
        si = 2;
        a[i] = q;
        si = 3;
        return q;
    }

    static IllegalStateException mine() { return new IllegalStateException("mine"); }

    static int count;
    static long digest;
    static void show(Object o) { digest = digest * 31 + String.valueOf(o).hashCode(); System.out.println(count++ + " " + o); }
    interface Code { Object run(); }
    static void run(String name, Code c) {
        Object r = null;
        for (int i = 0; i < rounds; i++) {
            try { r = c.run(); } catch (Throwable t) {
                StackTraceElement[] s = t.getStackTrace();
                r = t.getClass().getName() + (t instanceof NullPointerException || t instanceof ClassCastException ? "" : ": " + t.getMessage()) + " at " + s[0] + " < " + s[1].getMethodName();
            }
        }
        show(name + " " + r);
    }
    /** The second makes the runs that allocate a lot longer. */
    static int rounds = 3, scale = 100;

    public static void main(String[] args) {
        if (args.length > 0) rounds = Integer.parseInt(args[0]);
        if (args.length > 1) scale = Integer.parseInt(args[1]);
        run(rounds, scale);
    }
    /** A digest of what it prints. */
    static long run(int r0, int s0) {
        rounds = r0; scale = s0; count = 0; digest = 0;
        Object token = new Object();
        Fields f = new Fields();
        for (int r = 0; r < rounds; r++) {
            putAll(f, r % 2 == 0, (byte) (r * 91), (char) (r * 7777), (short) (r * -9999), r * 123456789, r * 0x123456789abL, r * 1.25f, r / 3.0, r % 3 == 0 ? null : token);
            if (r % 7 < 3) show("fields " + sumAll(f) + " " + f.z + f.b + (int) f.c + f.s + f.i + f.j + f.f + f.d + (f.o == token) + f.vi + f.vj + (f.vo == f.o) + f.vz);
            putStatics(r % 2 == 1, (byte) (r * 91), (char) (r * 7777), (short) (r * -9999), r * 123456789, r * 0x123456789abL, r * 1.25f, r / 3.0, r % 3 == 0 ? null : token);
            if (r % 7 < 3) show("statics " + sumStatics() + " " + sz + sb + (int) sc + ss + si + sj + sf + sd + (so == token) + svi + svd);
        }
        putConstants(f); show(sumAll(f) + " " + f.b + f.s + f.vj + f.f + f.d);
        putStaticConstants(); show(sumStatics());

        for (int n : new int[] {0, 1, 7, 100}) {
            boolean[] z = new boolean[n]; byte[] b = new byte[n]; char[] c = new char[n]; short[] s = new short[n];
            int[] i = new int[n]; long[] j = new long[n]; float[] g = new float[n]; double[] d = new double[n];
            for (int r = 0; r < rounds; r++) { fill(z, b, c, s, i, j, g, d, r * 1001 - 5); if (r < 5) show(sum(z, b, c, s, i, j, g, d)); }
        }
        int[] ci = new int[4]; byte[] cb = new byte[4]; long[] cl = new long[3]; Object[] co = {token, null};
        for (int r = 0; r < rounds; r++) constantIndex(ci, cb, cl, co, token);
        show(ci[3] + " " + cb[1] + cb[2] + cb[3] + " " + cl[2] + (co[0] == null) + (co[1] == token));
        for (int r = 0; r < rounds; r++) if (trace(matrix(r % 40)) < 0) show("negative");
        show(trace(matrix(33)));

        for (int r = 0; r < rounds; r++) if (length(cells(r * 10)) != r * 10) show("lost cells");
        show(length(cells(200 * scale)));
        for (int r = 0; r < rounds; r++) check(survivors(100, 7));
        show(check(survivors(500 * scale, 11)));
        Object[] in = {"a", "b", "c", "d", "e", "f", "g", "h"};
        long k = 0;
        for (int r = 0; r < rounds; r++) k += manyLive(100 + r, in);
        k += manyLive(1000 * scale + 1, in);
        show(k + java.util.Arrays.toString(in));
        run("negative size", () -> sized(-1));
        run("size", () -> sized(1000).length);
        for (int n : new int[] {0, 1, 2, 3, 5, 9, 17, 1000, 300000})
            for (int t = 0; t < 10; t++) { int m = t, size = n; if (n < 1000 || t % 4 == 1) run("kind", () -> { Object o = kinds(m, size); return o.getClass().getName() + java.lang.reflect.Array.getLength(o); }); }
        run("zeros", () -> { long[] junk = new long[500]; java.util.Arrays.fill(junk, -1); return zeros((long[]) kinds(5, 333)); });

        Object[] all = {new A(), new B(), new D3(), new D6(), new D7(), new D8(), new D9(), "s", new Object[1], new int[1], new A[1], new B[2][3], new Shape[1], new Solid[1], new long[1][1], new Integer(5), null};
        for (Object o : all) {
            run("is", () -> is(o));
            run("toA", () -> toA(o) == o); run("toD6", () -> toD6(o) == o); run("toD9", () -> toD9(o) == o); run("toShape", () -> toShape(o) == o);
            run("toArray", () -> toArray(o) == o); run("toInts", () -> toInts(o) == o);
            for (Object[] a : new Object[][] {new Object[1], new A[1], new D9[1], new Shape[1], new Object[1][], new int[1][], new Shape[1][], new String[1], new Cloneable[1]})
                run("store in " + a.getClass().getSimpleName(), () -> { store(a, 0, o); return a[0] == o; });
        }
        run("storeNull", () -> { String[] a = {"x"}; storeNull(a, 0); return a[0]; });
        for (int i = 0; i < 4; i++) { int m = i; run("constant", () -> constant(m)); }

        int[] ints = {-7, 7, 0, 1, -1, Integer.MIN_VALUE, Integer.MAX_VALUE};
        for (int x : ints) for (int y : ints) {
            run("idiv " + x + " " + y, () -> divide(x, y)); run("irem", () -> remainder(x, y));
            long lx = x == Integer.MIN_VALUE ? Long.MIN_VALUE : x, ly = y;
            run("ldiv", () -> divide(lx, ly)); run("lrem", () -> remainder(lx, ly));
        }
        run("unused", () -> unusedDivision(1, 0)); run("by zero", () -> byZero(4));
        int[] five = {1, 2, 3, 4, 5};
        for (int i : new int[] {-1, 0, 4, 5, Integer.MIN_VALUE, Integer.MAX_VALUE}) { run("load", () -> load(five, i)); run("unused load", () -> unusedLoad(five, i)); }
        run("constant load", () -> constantLoad(five)); run("null array", () -> load(null, 0));
        run("null field", () -> field(null)); run("null put", () -> { putField(null, "x"); return 1; }); run("null length", () -> arrayLength(null));
        run("null store", () -> { store(null, 0, "x"); return 1; }); run("bad store", () -> { store(new Object[2], 2, "x"); return 1; });
        IllegalStateException e = mine();
        run("no throw", () -> thrower(e, 1)); run("throw", () -> thrower(e, 4)); run("throw null", () -> thrower(null, 4));
        run("order", () -> { try { return order(five, 9, 1, 0); } finally { show(si); } });
        run("order", () -> { try { return order(five, 9, 1, 1); } finally { show(si); } });
        run("order", () -> { try { return order(five, 2, 6, 2) + five[2]; } finally { show(si); } });
        show("done");
        return digest;
    }
}
