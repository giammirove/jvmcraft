/** Loops that C2 does with vectors: each kind of element and operation, arrays that are the same one, and all short lengths. */
public class TestC2Vectors {
    static final int N = 150;
    static long hash;
    static void add(long v) { hash = hash * 31 + v; }
    static void add(int[] a) { for (int i = 0; i < a.length; i++) add(a[i]); }

    static int[] ints(int n, int seed) { int[] a = new int[n]; for (int i = 0; i < n; i++) a[i] = (seed += 0x61c88647) ^ i << 3; return a; }
    static long[] longs(int n, int seed) { long[] a = new long[n]; for (int i = 0; i < n; i++) a[i] = (seed += 0x61c88647) * 0x5deece66dL; return a; }
    static byte[] bytes(int n, int seed) { byte[] a = new byte[n]; for (int i = 0; i < n; i++) a[i] = (byte) ((seed += 0x61c88647) >> 13); return a; }
    static short[] shorts(int n, int seed) { short[] a = new short[n]; for (int i = 0; i < n; i++) a[i] = (short) ((seed += 0x61c88647) >> 13); return a; }
    static char[] chars(int n, int seed) { char[] a = new char[n]; for (int i = 0; i < n; i++) a[i] = (char) ((seed += 0x61c88647) >> 13); return a; }
    static float[] floats(int n, int seed) { float[] a = new float[n]; for (int i = 0; i < n; i++) a[i] = (seed += 0x61c88647) / 1000f; return a; }
    static double[] doubles(int n, int seed) { double[] a = new double[n]; for (int i = 0; i < n; i++) a[i] = (seed += 0x61c88647) / 1000d; return a; }

    // Operations
    static void intOps(int[] a, int[] b, int[] c, int k) {
        for (int i = 0; i < c.length; i++) c[i] = (a[i] * 3 + (b[i] ^ k)) - (a[i] & b[i]) + ((a[i] | k) << 5) + (b[i] >> 7) + (a[i] >>> 9) + a[i] * b[i];
    }
    static void minMax(int[] a, int[] b, int[] c) { for (int i = 0; i < c.length; i++) c[i] = Math.min(a[i], b[i]) ^ Math.max(a[i], 77); }
    static void longOps(long[] a, long[] b, long[] c, long k) {
        for (int i = 0; i < c.length; i++) c[i] = (a[i] + (b[i] ^ k)) - (a[i] & b[i]) + ((a[i] | k) << 5) + (a[i] >>> 9);
    }
    static void longNotAll(long[] a, long[] b, long[] c) { for (int i = 0; i < c.length; i++) c[i] = a[i] * b[i] + (a[i] >> 3); }
    static void floatOps(float[] a, float[] b, float[] c, float k) { for (int i = 0; i < c.length; i++) c[i] = (a[i] * k + b[i]) / (a[i] - 0.5f); }
    static void doubleOps(double[] a, double[] b, double[] c, double k) { for (int i = 0; i < c.length; i++) c[i] = Math.sqrt(a[i] * k + b[i]) / (a[i] - 0.5); }
    static void byteOps(byte[] a, byte[] b, byte[] c, int k) { for (int i = 0; i < c.length; i++) c[i] = (byte) ((a[i] + b[i]) ^ k - a[i]); }
    static void byteShift(byte[] a, byte[] c) { for (int i = 0; i < c.length; i++) c[i] = (byte) (a[i] >> 2); }
    static void shortOps(short[] a, short[] b, short[] c, int k) { for (int i = 0; i < c.length; i++) c[i] = (short) (a[i] * b[i] + k); }
    static void charOps(char[] a, char[] b, char[] c, int k) { for (int i = 0; i < c.length; i++) c[i] = (char) (a[i] - b[i] & k); }
    static void not(boolean[] a, boolean[] c) { for (int i = 0; i < c.length; i++) c[i] = !a[i]; }
    static void fillAll(boolean[] a, byte[] b, char[] c, float[] f, long[] l, int k) {
        for (int i = 0; i < a.length; i++) a[i] = true;
        for (int i = 0; i < b.length; i++) b[i] = (byte) k;
        for (int i = 0; i < c.length; i++) c[i] = (char) k;
        for (int i = 0; i < f.length; i++) f[i] = k;
        for (int i = 0; i < l.length; i++) l[i] = k;
    }

    // Other kinds of elements
    static void widen(byte[] b, short[] s, char[] c, int[] to) { for (int i = 0; i < to.length; i++) to[i] = b[i] + s[i] * c[i] + (b[i] & 0xff); }
    static void toLong(int[] a, long[] to) { for (int i = 0; i < to.length; i++) to[i] = a[i] + 5L; }
    static void toDouble(int[] a, float[] f, double[] to) { for (int i = 0; i < to.length; i++) to[i] = a[i] * 0.5 + f[i]; }
    static void toFloat(int[] a, float[] to) { for (int i = 0; i < to.length; i++) to[i] = a[i]; }
    static void narrow(int[] a, byte[] to) { for (int i = 0; i < to.length; i++) to[i] = (byte) a[i]; }

    // The number that the loop counts
    static void index(int[] a, int k) { for (int i = 0; i < a.length; i++) a[i] = i * k + (i ^ 5); }
    static void indexFrom(int[] a, int from, int to) { for (int i = from; i < to; i++) a[i] = i; }
    static void indexLong(long[] a) { for (int i = 0; i < a.length; i++) a[i] = i; }
    static void down(int[] a, int[] b) { for (int i = a.length - 1; i >= 0; i--) a[i] = b[i] + i; }
    static void every2nd(int[] a, int[] b) { for (int i = 0; i < a.length; i += 2) a[i] = b[i] + 1; }
    static void twoAtOnce(int[] a, int[] b) { for (int i = 0; i + 1 < a.length; i += 2) { a[i] = b[i] + 1; a[i + 1] = b[i + 1] + 1; } }

    // Reductions
    static int sum(int[] a) { int r = 3; for (int i = 0; i < a.length; i++) r += a[i]; return r; }
    static int sumOfBytes(byte[] a) { int r = 3; for (int i = 0; i < a.length; i++) r += a[i]; return r; }
    static int sumOfTwo(int[] a, int[] b) { int r = 0; for (int i = 0; i < a.length; i++) r += a[i] * b[i] + (a[i] ^ 3); return r; }
    static long sumLong(int[] a) { long r = 7; for (int v : a) r += v; return r; }
    static long sumLongs(long[] a) { long r = 7; for (long v : a) r ^= v; return r; }
    static int product(int[] a) { int r = 1; for (int i = 0; i < a.length; i++) r *= a[i] | 1; return r; }
    static int bits(int[] a) { int r = -1, o = 0, x = 0; for (int i = 0; i < a.length; i++) { r &= a[i] | 0xff; o |= a[i] & 0xf0f; x ^= a[i]; } return r + o * 31 + x; }
    static int least(int[] a) { int r = Integer.MAX_VALUE; for (int i = 0; i < a.length; i++) r = Math.min(r, a[i]); return r; }
    static int greatest(int[] a) { int r = Integer.MIN_VALUE; for (int i = 0; i < a.length; i++) r = Math.max(r, a[i]); return r; }
    static double sumDouble(double[] a) { double r = 0; for (double v : a) r += v; return r; }
    /** It is seen on the way. */
    static int prefix(int[] a, int[] b) { int r = 0; for (int i = 0; i < a.length; i++) { r += a[i]; b[i] = r; } return r; }
    static int sumAndStore(int[] a, int[] b) { int r = 0; for (int i = 0; i < a.length; i++) { r += a[i]; b[i] = a[i] + 1; } return r; }
    static int last(int[] a, int[] b) { int v = 0, i = 0; for (; i < a.length; i++) { v = a[i]; b[i] = v; } return v + i; }
    static int recurrence(int[] a) { int r = 1; for (int i = 0; i < a.length; i++) r = r * 31 + a[i]; return r; }

    // The same array
    static void shift1(int[] a) { for (int i = 1; i < a.length; i++) a[i] = a[i - 1] + 1; }
    static void shift3(int[] a) { for (int i = 3; i < a.length; i++) a[i] = a[i - 3] + 1; }
    static void shift8(int[] a) { for (int i = 8; i < a.length; i++) a[i] = a[i - 8] + 1; }
    static void shift20(int[] a) { for (int i = 20; i < a.length; i++) a[i] = a[i - 20] + 1; }
    static void ahead(int[] a) { for (int i = 0; i < a.length - 1; i++) a[i] = a[i + 1] + 1; }
    static void ahead5(int[] a) { for (int i = 0; i < a.length - 5; i++) a[i] = a[i + 5] + 1; }
    static void perhapsSame(int[] a, int[] b, int by) { for (int i = 0; i < a.length - 20; i++) a[i + by] = b[i] + 1; }
    static void perhapsSame1(int[] a, int[] b) { for (int i = 0; i < a.length - 1; i++) a[i + 1] = b[i] + 1; }
    static void twoStores(int[] a) { for (int i = 0; i < a.length - 1; i++) { a[i] = i; a[i + 1] = -i; } }
    static void twoStoresBack(int[] a) { for (int i = 1; i < a.length; i++) { a[i] = i; a[i - 1] = -i; } }
    static int storeAndLoad(int[] a, int k) { int r = 0; for (int i = 0; i < a.length - 1; i++) { a[i] = k; r += a[i + 1]; } return r; }
    static int loadAndStore(int[] a, int k) { int r = 0; for (int i = 0; i < a.length - 1; i++) { r += a[i]; a[i + 1] = k ^ i; } return r; }
    static void swap(int[] a, int[] b) { for (int i = 0; i < a.length; i++) { int t = a[i]; a[i] = b[i]; b[i] = t; } }
    static void indirect(int[] a, int[] at, int[] to) { for (int i = 0; i < to.length; i++) to[i] = a[(at[i] & 0x7fffffff) % a.length]; }
    static void offsets(int[] a, int[] b, int x, int y, int n) { for (int i = 0; i < n; i++) a[x + i] = b[y + i] + 1; }

    // Nested, with values that vectors have in between
    static double nested(double[][] m, double[] v, double k) {
        double r = 0;
        for (int i = 0; i < m.length; i++) {
            double[] row = m[i];
            double by = v[i] * k;
            for (int j = 0; j < row.length; j++) row[j] = row[j] * by + v[j];
            r += row[i];
            int[] fresh = new int[i + 1];
            for (int j = 0; j < row.length; j++) row[j] += k;
            r += fresh.length;
        }
        return r;
    }
    static double mixed(double[] a, int[] b, double k) {
        double r = 0.1;
        for (int i = 0; i < a.length; i++) a[i] = a[i] * k;
        for (int i = 0; i < a.length; i++) r = r / 3 + a[i];
        for (int i = 0; i < b.length; i++) b[i] += 5;
        return Math.sin(r) + r % 7 + (int) r + (float) r + Math.floor(r);
    }

    static void round(int n, int seed) {
        int[] a = ints(n, seed), b = ints(n, seed + 1), c = new int[n];
        long[] l = longs(n, seed), m = longs(n, seed + 2), o = new long[n];
        byte[] by = bytes(n, seed), bz = bytes(n, seed + 3), bo = new byte[n];
        short[] s = shorts(n, seed), t = shorts(n, seed + 1), so = new short[n];
        char[] h = chars(n, seed), g = chars(n, seed + 5), co = new char[n];
        float[] f = floats(n, seed), e = floats(n, seed + 1), fo = new float[n];
        double[] d = doubles(n, seed), q = doubles(n, seed + 1), dd = new double[n];
        boolean[] z = new boolean[n], y = new boolean[n];
        intOps(a, b, c, seed); add(c); minMax(a, b, c); add(c);
        longOps(l, m, o, seed); for (long v : o) add(v); longNotAll(l, m, o); for (long v : o) add(v);
        floatOps(f, e, fo, seed); for (float v : fo) add(Float.floatToIntBits(v));
        doubleOps(d, q, dd, seed); for (double v : dd) add(Double.doubleToLongBits(v));
        byteOps(by, bz, bo, seed); for (byte v : bo) add(v); byteShift(by, bo); for (byte v : bo) add(v);
        shortOps(s, t, so, seed); for (short v : so) add(v); charOps(h, g, co, seed); for (char v : co) add(v);
        for (int i = 0; i < n; i += 3) z[i] = true;
        not(z, y); for (boolean v : y) add(v ? 1 : 2);
        fillAll(z, bo, co, fo, o, seed); for (int i = 0; i < n; i++) add((z[i] ? 1 : 0) + bo[i] + co[i] + (long) fo[i] + o[i]);
        widen(by, s, h, c); add(c); toLong(a, o); for (long v : o) add(v);
        toDouble(a, f, dd); for (double v : dd) add(Double.doubleToLongBits(v)); toFloat(a, fo); for (float v : fo) add(Float.floatToIntBits(v));
        narrow(a, bo); for (byte v : bo) add(v);
        index(c, seed); add(c); indexFrom(c, n / 3, n - n / 5); add(c); indexLong(o); for (long v : o) add(v);
        down(c, b); add(c); every2nd(c, a); add(c); twoAtOnce(c, b); add(c);
        add(sum(a)); add(sumOfBytes(by)); add(sumOfTwo(a, b)); add(sumLong(a)); add(sumLongs(l)); add(product(a)); add(bits(a)); add(least(a)); add(greatest(a));
        add(Double.doubleToLongBits(sumDouble(d))); add(prefix(a, c)); add(c); add(sumAndStore(a, c)); add(c); add(last(a, c)); add(c); add(recurrence(a));
        shift1(c); add(c); c = a.clone(); shift3(c); add(c); c = a.clone(); shift8(c); add(c); c = a.clone(); shift20(c); add(c);
        c = a.clone(); ahead(c); add(c); ahead5(c); add(c);
        for (int k = 0; k < 20; k += 3) { c = a.clone(); perhapsSame(c, c, k); add(c); perhapsSame(c, a, k); add(c); }
        c = a.clone(); perhapsSame1(c, c); add(c); perhapsSame1(c, a); add(c); twoStores(c); add(c); twoStoresBack(c); add(c);
        c = a.clone(); add(storeAndLoad(c, seed)); add(c); c = a.clone(); add(loadAndStore(c, seed)); add(c);
        int[] w = b.clone(); swap(c, w); add(c); add(w); swap(c, c); add(c);
        if (n > 0) indirect(a, b, c); add(c);
        if (n > 9) { offsets(c, a, 3, 5, n - 9); add(c); offsets(c, c, 5, 3, n - 9); add(c); offsets(c, c, 3, 5, n - 9); add(c); }
        double[][] rows = new double[Math.min(n, 9)][]; for (int i = 0; i < rows.length; i++) rows[i] = doubles(n, seed + i);
        add(Double.doubleToLongBits(nested(rows, d, 1.0001))); for (double[] row : rows) for (double v : row) add(Double.doubleToLongBits(v));
        add(Double.doubleToLongBits(mixed(d, c, 1.5))); add(c);
    }

    public static void main(String[] args) {
        for (int k = 0; k < 40; k++) {
            for (int n = 0; n < N; n += k % 4 == 0 ? 1 : 7) round(n, k * 1000 + n);
            round(1000 + k, k);
            System.out.println(k + " " + hash);
        }
    }
}
