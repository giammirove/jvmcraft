/** Loops whose branches only choose between values: vectors do both ways. */
public class TestBranchesInVectors {
    static long split(int[] a) { long r = 0; for (int i = 0; i < a.length; i++) if (i < 1000) r += a[i]; else r -= a[i]; return r; }
    static long bit(int[] a) { long r = 0; for (int i = 0; i < a.length; i++) if ((a[i] & 65536) == 0) r += a[i]; else r -= a[i]; return r; }
    static int count(int[] a, int x) { int n = 0; for (int i = 0; i < a.length; i++) if (a[i] > x) n++; return n; }
    static int positive(int[] a) { int n = 0; for (int i = 0; i < a.length; i++) if (a[i] >= 0) n += a[i]; return n; }
    static int three(int[] a, int lo, int hi) { int n = 0; for (int i = 0; i < a.length; i++) { if (a[i] < lo) n += 3; else if (a[i] > hi) n -= a[i]; else n += i; } return n; }
    static int two(int[] a, int[] b) { int n = 7; for (int i = 0; i < a.length; i++) { if (a[i] != b[i]) n += 5; if (a[i] <= b[i]) n += b[i]; } return n; }
    static int xor(int[] a, int[] b) { int n = 7; for (int i = 0; i < a.length; i++) if (a[i] < b[i]) n ^= a[i]; return n; }
    static int product(int[] a) { int n = 1; for (int i = 0; i < a.length; i++) if ((a[i] & 1) != 0) n *= a[i]; return n; }
    static long longs(long[] a, long x) { long n = 0; for (int i = 0; i < a.length; i++) if (a[i] == x || a[i] > 5) n += a[i]; else n -= 1; return n; }
    static void clamp(int[] a, int[] to, int lo) { for (int i = 0; i < a.length; i++) { int v = a[i]; to[i] = v < lo ? lo - i : v * 3; } }
    static void doubles(int[] a, double[] d, double[] to) { for (int i = 0; i < a.length; i++) { double v = d[i]; to[i] = a[i] > 0 ? v * 2 : v - 1; } }
    static void floats(int[] a, float[] d, float[] to) { for (int i = 0; i < a.length; i++) { float v = d[i]; if (a[i] > i) v = v * v; to[i] = v; } }
    static void bytes(byte[] a, byte[] to) { for (int i = 0; i < a.length; i++) to[i] = (byte) (a[i] > 3 ? a[i] + 1 : 7); }
    static int stored(int[] a, int[] to) { int n = 0; for (int i = 0; i < a.length; i++) { if (a[i] > 0) { to[i] = a[i]; n++; } } return n; }
    static int guarded(int[] a, int[] b) { int n = 0; for (int i = 0; i < a.length; i++) if (i < b.length) n += b[i]; else n += a[i]; return n; }
    static int shifted(int[] a, int k) { int n = 0; for (int i = 0; i < a.length; i++) if (i >= 3 && i < a.length - 3) n += a[i - 3] - a[i + 3] * k; return n; }
    static int onSum(int[] a) { int n = 0; for (int i = 0; i < a.length; i++) if (n < 1000) n += a[i] & 63; else n -= 900; return n; }
    static int twice(int[] a) { int n = 1; for (int i = 0; i < a.length; i++) if (a[i] > 0) n += n; else n += 3; return n; }
    static int mixed(int[] a) { int n = 1; for (int i = 0; i < a.length; i++) if (a[i] > 0) n += a[i]; else n ^= 3; return n; }
    static int reversed(int[] a) { int n = 1; for (int i = 0; i < a.length; i++) if (a[i] > 0) n = a[i] - n; else n += 3; return n; }
    static int last(int[] a, int x) { int at = -1; for (int i = 0; i < a.length; i++) if (a[i] == x) at = i; return at; }
    static int divides(int[] a, int[] b) { int n = 0; for (int i = 0; i < a.length; i++) if (b[i] != 0) n += a[i] / b[i]; return n; }

    static void border(int[] a, int[] to, int from, int until) { for (int i = 0; i < a.length; i++) { if (i < from) to[i] = -1; else if (i <= until) to[i] = a[i] - i; else to[i] = 9; } }
    static int above(int[] a, int k) { int n = 0; for (int i = 2; i < a.length; i++) { if (i > k) n += a[i]; else n ^= i; if (k + 5 >= i) n -= 3; } return n; }
    static int steps(int[] a, int k) { int n = 0; for (int i = 1; i < a.length; i += 3) n = i >= k ? n * 3 + a[i] : n - a[i]; return n; }
    static int down(int[] a, int k) { int n = 0; for (int i = a.length - 1; i >= 0; i--) n = i >= k ? n * 3 + a[i] : n - a[i]; return n; }
    static int thrown(int[] a, int[] b, int k) { int n = 0, i = 0; try { for (; i < a.length; i++) { if (i < k) n += a[i]; else { n -= b[i]; b[i] = n; } } } catch (ArrayIndexOutOfBoundsException e) { n = n * 31 + i; } return n; }
    static String text(int[] a, int k) { StringBuilder s = new StringBuilder(); for (int i = 0; i < a.length; i++) { s.append(a[i]); if (i < k) s.append(','); } return s.toString(); }

    static int hash(int[] a) { int h = 0; for (int x : a) h = h * 31 + x; return h; }
    static long digest(int length, int seed) {
        int[] a = new int[length], b = new int[length], to = new int[length], shorter = new int[length * 2 / 3];
        long[] l = new long[length]; double[] d = new double[length], dt = new double[length]; float[] f = new float[length], ft = new float[length]; byte[] y = new byte[length], yt = new byte[length];
        int x = seed;
        for (int i = 0; i < length; i++) { x = x * 1664525 + 1013904223; a[i] = x >> (i % 3 * 12); b[i] = i % 5 == 0 ? a[i] : x >>> 28; l[i] = i % 4 - 1 + (long) x * (i % 2); d[i] = f[i] = x >> 9; y[i] = (byte) x; }
        for (int i = 0; i < shorter.length; i++) shorter[i] = a[i] ^ 99;
        long h = split(a); h = h * 31 + bit(a); h = h * 31 + count(a, 100); h = h * 31 + positive(a); h = h * 31 + three(a, -900, 1 << 20); h = h * 31 + two(a, b);
        h = h * 31 + xor(a, b); h = h * 31 + product(a); h = h * 31 + longs(l, -1); clamp(a, to, 50); h = h * 31 + hash(to);
        doubles(a, d, dt); for (double v : dt) h = h * 31 + Double.doubleToLongBits(v); floats(b, f, ft); for (float v : ft) h = h * 31 + Float.floatToIntBits(v);
        bytes(y, yt); for (byte v : yt) h = h * 31 + v; h = h * 31 + stored(b, to); h = h * 31 + hash(to); h = h * 31 + guarded(a, shorter); h = h * 31 + shifted(a, seed);
        h = h * 31 + onSum(a); h = h * 31 + twice(a); h = h * 31 + mixed(a); h = h * 31 + reversed(a); h = h * 31 + last(b, 3); h = h * 31 + divides(a, b);
        int k = seed % (length + 3) - 1;
        border(a, to, k, k * 2); h = h * 31 + hash(to); h = h * 31 + above(a, k); h = h * 31 + steps(a, k); h = h * 31 + down(a, k);
        h = h * 31 + thrown(a, shorter, k) + thrown(a, b, k); h = h * 31 + hash(shorter) + text(b, k).hashCode();
        h = h * 31 + above(a, Integer.MAX_VALUE) + above(a, Integer.MIN_VALUE) + steps(a, Integer.MAX_VALUE) + down(a, Integer.MIN_VALUE);
        return h;
    }

    public static void main(String[] args) {
        for (int k = 0; k < 6; k++) {
            long h = 0;
            for (int length = 0; length < 1100; length = length < 40 ? length + 1 : length * 5 / 4) for (int seed = 0; seed < 20; seed++) h = h * 31 + digest(length, seed * 7919);
            System.out.println(h);
        }
    }
}
