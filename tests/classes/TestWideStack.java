/** long, float and double values on the operand stack: arithmetic, comparisons, conversions, and every way in and out. */
public class TestWideStack {
    static long digest;
    static void mix(long v) { digest = digest * 31 + v; }
    static void mix(float v) { mix((long) Float.floatToRawIntBits(v)); }
    static void mix(double v) { mix(Double.doubleToRawLongBits(v)); }

    static final long[] L = {0, 1, -1, 2, 63, 64, -7, 1L << 31, 1L << 32, Long.MAX_VALUE, Long.MIN_VALUE, 0x123456789ABCDEFL};
    static final float[] F = {0f, -0f, 1f, -1.5f, 3.25f, 1e10f, -3e30f, Float.MIN_VALUE, Float.MAX_VALUE, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY, Float.NaN};
    static final double[] D = {0d, -0d, 1d, -1.5d, 3.25d, 1e10, -3e300, Double.MIN_VALUE, Double.MAX_VALUE, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.NaN};
    static long sl; static float sf; static double sd;
    long l; float f; double d; int i; volatile long vl; volatile float vf; volatile double vd;

    static void longs(long a, long b) {
        mix(a + b); mix(a - b); mix(a * b); mix(a & b); mix(a | b); mix(a ^ b); mix(-a); mix(~b);
        try { mix(a / b); } catch (ArithmeticException e) { mix(1); }
        try { mix(3 + a % b); } catch (ArithmeticException e) { mix(2); }
        mix(a << b); mix(a >> b); mix(a >>> b); mix(a << (int) b); mix(a >>> 29 ^ a);
        mix((a < b ? 1 : 0) + (a <= b ? 2 : 0) + (a > b ? 4 : 0) + (a >= b ? 8 : 0) + (a == b ? 16 : 0) + (a != b ? 32 : 0));
        mix((int) a); mix((float) a); mix((double) a); mix((short) a + (byte) b + (char) a);
        mix(a > b ? a : b);
        mix(a + 1 - (b * 5L + (a ^ (b | 0x5555L))));
    }
    static void floats(float a, float b) {
        // Results can be NaN: compare them as canonical NaNs.
        mix((long) Float.floatToIntBits(a + b)); mix((long) Float.floatToIntBits(a - b)); mix((long) Float.floatToIntBits(a * b));
        mix((long) Float.floatToIntBits(a / b)); mix((long) Float.floatToIntBits(a % b)); mix((long) Float.floatToIntBits(-a));
        mix((a < b ? 1 : 0) + (a <= b ? 2 : 0) + (a > b ? 4 : 0) + (a >= b ? 8 : 0) + (a == b ? 16 : 0) + (a != b ? 32 : 0));
        mix((!(a < b) ? 1 : 0) + (!(a >= b) ? 2 : 0));
        mix((int) a); mix((long) a); mix(Double.doubleToLongBits((double) a));
        mix((long) Float.floatToIntBits(a > b ? a : b)); mix((long) Float.floatToIntBits((a + 1.25f) * 0.999f - (b * 2f + 1f)));
    }
    static void doubles(double a, double b) {
        mix(Double.doubleToLongBits(a + b)); mix(Double.doubleToLongBits(a - b)); mix(Double.doubleToLongBits(a * b));
        mix(Double.doubleToLongBits(a / b)); mix(Double.doubleToLongBits(a % b)); mix(Double.doubleToLongBits(-a));
        mix((a < b ? 1 : 0) + (a <= b ? 2 : 0) + (a > b ? 4 : 0) + (a >= b ? 8 : 0) + (a == b ? 16 : 0) + (a != b ? 32 : 0));
        mix((!(a < b) ? 1 : 0) + (!(a >= b) ? 2 : 0));
        mix((int) a); mix((long) a); mix((long) Float.floatToIntBits((float) a));
        mix(Double.doubleToLongBits(a > b ? a : b)); mix(Double.doubleToLongBits((a + 1.25) * 0.999 - (b * 2 + 1)));
    }

    static long lid(long v) { return v; }
    static float fid(float v) { return v; }
    static double did(double v) { return v; }
    static synchronized double dsync(double v) { return v; }
    static double many(int a, long b, float c, double d, Object e, long f, double g, float h) {
        return a + b * 2.0 + c * 3 + d * 5 + (e == null ? 7 : 11) + f * 13.0 + g * 17 + h * 19;
    }
    static long deep(int n, long acc, double x) { return n == 0 ? acc + (long) x : acc + deep(n - 1, acc * 3 + n, x * 1.5 + n); }

    /** Values that stay below the top while others are pushed, stored, returned or thrown away. */
    void moves(int k) {
        long a = k * 0x9E3779B97F4A7C15L; float b = k * 0.37f; double c = k * -1.9e5;
        l = a; f = b; d = c; i = k; vl = -a; vf = -b; vd = -c; sl = a ^ 5; sf = b + 5; sd = c - 5;
        mix(l + vl * 3 + sl); mix(f + vf * 3 + sf); mix(d + vd * 3 + sd);
        long l1, l2; float f1, f2; double d1, d2;
        l1 = l2 = a + 1; f1 = f2 = b + 1; d1 = d2 = c + 1;
        mix(l1 + l2); mix(f1 * f2); mix(d1 * d2);
        mix(l++ + ++l); mix(f++ + ++f); mix(d++ + ++d); mix(sl++ - --sl); mix(sd++ * --sd);
        l += k; l <<= 3; l ^= a; f *= b; d /= 3; mix(l); mix(f); mix(d);
        long[] la = {a, a + 1, a + 2}; float[] fa = {b, b + 1, b + 2}; double[] da = {c, c + 1, c + 2};
        la[1] += la[2] * la[0]; fa[1] += fa[2] * fa[0]; da[1] += da[2] * da[0];
        mix(la[1]++ + la[1]); mix(fa[1]-- + fa[1]); mix(da[1]++ + da[1]);
        mix(la[k & 1] = a >>> 3); mix(fa[k & 1] = b / 3); mix(da[k & 1] = c / 3);
        mix(lid(a) + lid(l) * lid(3)); mix(fid(b) + fid(f) * fid(3)); mix(did(c) + did(d) * dsync(3));
        mix(many(k, a, b, c, null, l, d, f)); mix(many(k, lid(a), fid(b), did(c), this, 1L, 2.0, 3f));
        lid(a); fid(b); did(c); // results dropped
        mix(a + (long) (b + (float) (c + (double) (k + (k > 3 ? a : l)))));
        mix(deep(k & 15, a, c));
        mix((k & 1) == 0 ? a : (long) c); mix((k & 1) == 0 ? c : (double) a); mix((k & 2) == 0 ? b : f);
        mix(Long.numberOfTrailingZeros(a | 1L << 40) + Math.max(c, d) + Math.abs(b) + Math.sqrt(k));
    }

    /** Back edges with a value on the stack, and long, float and double loop variables. */
    static void loops() {
        long n = 0; float x = 0; double y = 0;
        for (long j = 0; j < 3000; j++) n = n * 6364136223846793005L + j ^ n >>> 29;
        for (float j = 0; j < 300; j += 0.25f) x = (x + j) * 0.999f - 0.125f;
        for (double j = 300; j >= 0; j -= 0.5) y = (y + j) * 0.999 - 0.125;
        mix(n); mix(x); mix(y);
    }

    static void thrown(String name, Runnable r) {
        try { r.run(); System.out.println(name + " none"); }
        catch (RuntimeException e) { System.out.println(name + " " + (e instanceof NullPointerException ? e.getClass() : e) + " " + e.getStackTrace()[0].getMethodName() + ":" + e.getStackTrace()[0].getLineNumber()); }
    }
    static long div(long a, long b) { return 1 + a / b; }
    static long rem(long a, long b) { return 1 + a % b; }
    static double get(double[] a, int i) { return 1 + a[i]; }
    static float get(float[] a, int i) { return 1 + a[i]; }
    static void set(double[] a, int i, double v) { a[i] = v + 1; }
    static void set(float[] a, int i, float v) { a[i] = v + 1; }
    static void set(long[] a, int i, long v) { a[i] = v + 1; }
    static void putl(TestWideStack t, long v) { t.l = v + 1; }
    static void putf(TestWideStack t, float v) { t.f = v + 1; }
    static void putd(TestWideStack t, double v) { t.d = v + 1; }
    static double getd(TestWideStack t) { return 1 + t.d; }
    static float getf(TestWideStack t) { return t.f; }
    static void exceptions() {
        TestWideStack t = new TestWideStack();
        for (int k = 0; k < 5; k++) { putl(t, k); putf(t, k); putd(t, k); mix(getd(t)); mix(getf(t)); }
        thrown("div", () -> div(5, 0)); thrown("rem", () -> rem(5, 0));
        thrown("daload", () -> get(D, 12)); thrown("faload", () -> get(F, -1)); thrown("daload null", () -> get((double[]) null, 0));
        thrown("dastore", () -> set(new double[2], 2, 1)); thrown("fastore", () -> set(new float[2], 2, 1));
        thrown("lastore", () -> set(new long[2], 2, 1)); thrown("fastore null", () -> set((float[]) null, 2, 1));
        thrown("putl", () -> putl(null, 1)); thrown("putf", () -> putf(null, 1)); thrown("putd", () -> putd(null, 1));
        thrown("getd", () -> getd(null)); thrown("getf", () -> getf(null));
    }

    public static int run() {
        digest = 0;
        for (long a : L) for (long b : L) longs(a, b);
        System.out.println("longs " + digest);
        for (float a : F) for (float b : F) floats(a, b);
        System.out.println("floats " + digest);
        for (double a : D) for (double b : D) doubles(a, b);
        System.out.println("doubles " + digest);
        TestWideStack t = new TestWideStack();
        for (int k = 0; k < 200; k++) t.moves(k);
        System.out.println("moves " + digest);
        loops();
        exceptions();
        System.out.println("rest " + digest);
        return (int) (digest ^ digest >>> 32);
    }
    public static void main(String[] a) { System.out.println("digest " + run()); }
}
