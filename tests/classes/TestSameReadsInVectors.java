// Loops that read the same place in each iteration, which a store in them may change, and shifts of longs.
public class TestSameReadsInVectors {
    static final int N = 40;
    static final int[] A = new int[N * N], B = new int[N * N], C = new int[N * N];
    static final int[] SAME = A;
    static final long[] L = new long[N * N];

    static void multiply(int size) {
        for (int i = 0; i < size; i++) for (int k = 0; k < size; k++) for (int j = 0; j < size; j++) C[i * N + j] += A[i * N + k] * B[k * N + j];
    }
    // Inner loops that are unrolled as a whole, also with an array that is read and written.
    static final int[] P = new int[256], Q = new int[256], R = new int[256];
    static void small(int[] a, int[] b, int[] c) {
        for (int i = 0; i < 16; i++) for (int j = 0; j < 16; j++) { int v = 0; for (int k = 0; k < 16; k++) v += a[i * 16 + k] * b[k * 16 + j]; c[i * 16 + j] = v; }
    }
    static void smallKnown() {
        for (int i = 0; i < 16; i++) for (int j = 0; j < 16; j++) { int v = 0; for (int k = 0; k < 16; k++) v += P[i * 16 + k] * Q[k * 16 + j]; R[i * 16 + j] = v; }
    }
    static void smallSquare() {
        for (int i = 0; i < 16; i++) for (int j = 0; j < 16; j++) { int v = 0; for (int k = 0; k < 16; k++) v += P[i * 16 + k] * P[k * 16 + j]; P[i * 16 + j] = v; }
    }
    static int smallOutside(int from) { int v = 0; for (int j = 0; j < 9; j++) for (int k = 0; k < 14; k++) v += P[from + k * 16 - j] * (k - j); return v; }
    static long smalls(int seed) {
        for (int i = 0; i < 256; i++) { P[i] = A[i] & 1023; Q[i] = B[i] & 511; }
        smallKnown(); long h = java.util.Arrays.hashCode(R);
        smallSquare(); small(P, Q, R); h = h * 31 + java.util.Arrays.hashCode(R); small(R, Q, R); h = h * 31 + java.util.Arrays.hashCode(R) + java.util.Arrays.hashCode(P);
        h = h * 31 + smallOutside(10 + (seed & 7));
        try { h += smallOutside(seed & 63); } catch (ArrayIndexOutOfBoundsException e) { h = h * 31 + 5; }
        return h;
    }
    // The read place is written by one of the iterations.
    static void known(int at, int size) { for (int j = 0; j < size; j++) A[j] += SAME[at] * 3; }
    static void unknown(int[] x, int[] y, int at) { for (int j = 0; j < x.length; j++) x[j] += y[at] + j; }
    static void before(int[] x, int[] y, int at) { for (int j = 0; j < x.length; j++) { int v = y[at]; x[j] = v - j; } }
    static void other(long[] x, int[] y, int at) { for (int j = 0; j < x.length; j++) x[j] = x[j] * 2 + y[at]; }
    static int sum(int[] x, int[] y, int at) { int s = 0; for (int j = 0; j < x.length; j++) s += x[j] * y[at]; return s; }
    static int never(int[] y, int at, int n) { int s = 7; for (int j = 0; j < n; j++) s += y[at] ^ j; return s; }
    static int inBranch(int[] x, int[] y, int at) { int s = 0; for (int j = 0; j < x.length; j++) if (x[j] > 5) s += y[at]; else s -= x[j]; return s; }

    static void shift0(long[] x) { for (int i = 0; i < x.length; i++) x[i] = (x[i] >> 0) + 1; }
    static void shift1(long[] x) { for (int i = 0; i < x.length; i++) x[i] = (x[i] >> 1) ^ i; }
    static void shift38(long[] x) { for (int i = 0; i < x.length; i++) x[i] += (x[i] << 13) >> 38; }
    static void shift63(long[] x) { for (int i = 0; i < x.length; i++) x[i] = (x[i] >> 63) - x[i]; }
    static void shift70(long[] x) { for (int i = 0; i < x.length; i++) x[i] = x[i] >> 70; }
    static void shiftBy(long[] x, int by) { for (int i = 0; i < x.length; i++) x[i] = x[i] >> by; }
    static long pack(int n, int from) {
        long sum = 0;
        for (int i = from; i < n; i++) {
            int x = (i * 7) & 0x3FFFFFF, y = (i * 3) & 0xFFF, z = (i * 5) & 0x3FFFFFF;
            long p = (((long) x & 0x3FFFFFF) << 38) | (((long) z & 0x3FFFFFF) << 12) | ((long) y & 0xFFF);
            sum += (p >> 38) ^ (((p << 52) >> 52) << 8) ^ (((p << 26) >> 38) << 16);
        }
        return sum;
    }

    static void fill(int seed) {
        for (int i = 0; i < N * N; i++) { seed = seed * 1103515245 + 12345; A[i] = seed >> 7; B[i] = seed >>> 11; C[i] = i; L[i] = (long) seed * seed * (seed | 1); }
    }
    static long digest() { long h = 0; for (int i = 0; i < N * N; i++) h = h * 31 + A[i] + B[i] * 7L + C[i] * 13L + L[i]; return h; }

    static long round(int seed) {
        fill(seed);
        int at = Math.floorMod(seed, N * N);
        long h = smalls(seed);
        multiply(seed % 3 == 0 ? N : at % N); h = h * 31 + digest();
        known(at % 70, 64 + at % 5); h = h * 31 + digest();
        unknown(A, A, at); h = h * 31 + digest();
        unknown(B, C, at); before(C, C, at); before(B, A, at); h = h * 31 + digest();
        other(L, A, at); h = h * 31 + sum(A, B, at) + sum(A, A, at) + inBranch(C, C, at) + inBranch(B, A, at);
        h = h * 31 + never(A, at, at % 50) + never(A, -1, 0);
        try { never(A, -1, 9); } catch (ArrayIndexOutOfBoundsException e) { h = h * 31 + 1; }
        shift1(L); h = h * 31 + digest(); shift38(L); h = h * 31 + digest(); shift0(L); h = h * 31 + digest();
        shiftBy(L, seed & 7); h = h * 31 + digest(); shift70(L); h = h * 31 + digest(); shift63(L); h = h * 31 + digest();
        return h * 31 + pack(at * 3, -at);
    }

    public static void main(String[] args) {
        long h = 0;
        for (int i = 0; i < 1500; i++) h = h * 31 + round(i * 7919 + 1);
        System.out.println(h);
    }
}
