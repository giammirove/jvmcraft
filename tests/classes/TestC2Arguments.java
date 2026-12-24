/** Arguments on the stack, from code of the first compiler to that of the second. */
public class TestC2Arguments {
    static final double[] NUMBERS = { 1.5, 2.5, 3.5, 4.5 };

    /** The last ones are on the stack. Too large to be inlined. */
    static double pick(double[] from, int a, int b, int c, int d, int e, int i, int j) {
        double x = from[i], y = from[j];
        if (a > b) x += c; else x -= d;
        if (c > d) y += e; else y -= a;
        if (b > e) x *= y; else x += y;
        return x + a + b + c + d + e;
    }
    /** Fills the same places with longs whose upper halves aren't 0. */
    static long fill(long a, long b, long c, long d, long e, long f, long g, long h, long i) {
        long x = a ^ b ^ c;
        if (d > e) x += f; else x -= g;
        if (f > g) x += h; else x -= i;
        if (h > i) x ^= a; else x ^= b;
        return x + c + d + e;
    }
    /** Not called often enough for the second compiler. */
    static double call(int n) {
        long x = 0x7f3e00000000L * (n + 1);
        long filled = fill(x, x + 1, x + 2, x + 3, x + 4, x + 5, x + 6, x + 7, x + 8);
        return pick(NUMBERS, n, 1, 2, 3, 4, n & 3, n + 1 & 3) + (filled & 7);
    }

    public static void main(String[] args) throws Exception {
        double sum = 0;
        for (int round = 0; round < 4; round++) {
            for (int n = 0; n < 1000; n++) sum += call(n);
            for (int n = 0; n < 60_000; n++) sum += pick(NUMBERS, n, 1, 2, 3, 4, n & 3, n + 1 & 3);
            // Until the second compiler is done.
            Thread.sleep(50);
        }
        System.out.println(sum);
    }
}
