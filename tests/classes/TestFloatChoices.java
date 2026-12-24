// Floats and doubles that are chosen by ints, by floats, and by several conditions.
public class TestFloatChoices {
    static final int N = 600;
    static final int[] I = new int[N];
    static final long[] L = new long[N];
    static final double[] D = new double[N];
    static final float[] F = new float[N];

    static double grad(int hash, double x, double y, double z) {
        int h = hash & 15;
        double u = h < 8 ? x : y, v = h < 4 ? y : (h == 12 || h == 14 ? x : z);
        return ((h & 1) == 0 ? u : -u) + ((h & 2) == 0 ? v : -v);
    }
    static double grads() { double s = 0; for (int i = 0; i < N; i++) s = s * 0.5 + grad(I[i], D[i], i, -0.0); return s; }
    static float floats() { float s = 0; for (int i = 0; i < N; i++) s += (I[i] & 3) == 1 ? F[i] : -F[i]; return s; }
    static float floatOr() { float s = 0; for (int i = 0; i < N; i++) { int h = I[i] & 7; s = s * 0.5f + (h == 2 || h == 5 ? F[i] : h > 5 ? 1.5f : -0.0f); } return s; }
    // As in noise: many of them in one loop, one after the other.
    static double noise() {
        double s = 0;
        for (int i = 0; i < N - 8; i++) {
            double x = i * 0.013, y = D[i], z = i * 0.041;
            s += (1 - x) * (grad(I[i], x, y, z) + grad(I[i + 1], x - 1, y, z)) + x * (grad(I[i + 2], x, y - 1, z) - grad(I[i + 3], x - 1, y - 1, z))
                + (1 - z) * (grad(I[i + 4], x, y, z - 1) + grad(I[i + 5], x - 1, y, z - 1)) - z * (grad(I[i + 6], x, y - 1, z - 1) + grad(I[i + 7], x - 1, y - 1, z - 1));
        }
        return s;
    }
    static double and() { double s = 0; for (int i = 0; i < N; i++) { int h = I[i] & 15; s = s * 0.5 + (h > 3 && h != 9 ? D[i] : 2.5); } return s; }
    static double or3() { double s = 0; for (int i = 0; i < N; i++) { int h = I[i] & 7; s = s * 0.5 + (h == 1 || h == 3 || h == 6 ? D[i] : 2.5); } return s; }
    static double unsignedLess() { double s = 0; for (int i = 0; i < N; i++) { int h = I[i]; s = s * 0.5 + (Integer.compareUnsigned(h, 1 << 30) < 0 || (h & 1) == 0 ? D[i] : i); } return s; }
    static double longs() { double s = 0; for (int i = 0; i < N; i++) s = s * 0.5 + (L[i] < 0 || L[i] > 1L << 62 ? D[i] : i); return s; }
    static double byFloats() { double s = 0; for (int i = 0; i < N; i++) s = s * 0.5 + (D[i] < 0.5 || F[i] == 1f ? D[i] : i); return Double.isNaN(s) ? 1 : s; }
    // The second condition may not be evaluated unless the first one fails.
    static double guarded(int[] a, int by) { double s = 0; for (int i = 0; i < N; i++) { int k = I[i] & 1023; s = s * 0.5 + (k >= a.length || a[k] > by ? 1.25 : D[i]); } return s; }
    static double divided() { double s = 0; for (int i = 0; i < N; i++) { int k = I[i] & 3; s = s * 0.5 + (k == 0 || 100 / k > 40 ? 1.25 : D[i]); } return s; }
    static double nested(int n) { double s = 0; for (int i = 0; i < n; i++) { int k = I[i] & 7; s += k < 2 ? (k == 0 ? 1.5 : D[i]) : k < 5 ? (k == 3 ? -0.0 : 2.5) : s * 0.25; } return s; }
    static double two() { double a = 0, b = 1; for (int i = 0; i < N; i++) { if ((I[i] & 1) == 0) { a = b + 1.5; b = i; } else { b = a * 0.5; a = -b; } } return a + b; }

    static int fill(int seed) {
        for (int i = 0; i < N; i++) {
            seed = seed * 1103515245 + 12345; I[i] = seed >> 13; L[i] = (long) seed * seed * (seed | 1);
            D[i] = i % 97 == 0 ? Double.NaN : (seed >> 9) * 1e-4; F[i] = i % 89 == 0 ? Float.NEGATIVE_INFINITY : (seed >> 11 & 15) * 0.25f;
            if (i % 97 == 0) D[i] = -0.0;
        }
        return seed;
    }
    static long bits(double d) { return Double.doubleToRawLongBits(Double.isNaN(d) ? Double.NaN : d); }
    static int[] small = new int[700];

    public static void main(String[] args) {
        long h = 0;
        int seed = 1;
        for (int i = 0; i < small.length; i++) small[i] = i * 37 % 101;
        for (int i = 0; i < 4000; i++) {
            if (i % 8 == 0) seed = fill(seed);
            for (double d : new double[] {grads(), noise(), floats(), floatOr(), and(), or3(), unsignedLess(), longs(), byFloats(), guarded(small, i % 101), divided(), nested(N - i % 3), two()}) h = h * 31 + bits(d);
        }
        System.out.println(h);
    }
}
