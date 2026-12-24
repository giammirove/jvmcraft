/** Leaf methods for C1: arithmetic, conversions, comparisons, switches, loops and spilling. */
public class TestC1Arith {
    static final int[] INTS = {0, 1, -1, 2, -2, 3, 7, -7, 8, 31, 32, 33, 63, 64, 127, 128, -128, -129, 255, 256, 32767, 32768, -32768, 65535, 65536,
        1000003, -1000003, Integer.MAX_VALUE, Integer.MAX_VALUE - 1, Integer.MIN_VALUE, Integer.MIN_VALUE + 1};
    static final long[] LONGS = {0, 1, -1, 2, -2, 7, -7, 63, 64, 65, 1L << 31, -(1L << 31), (1L << 31) - 1, 1L << 32, (1L << 32) + 5, 0x123456789abcdefL,
        -0x123456789abcdefL, Long.MAX_VALUE, Long.MIN_VALUE, Long.MIN_VALUE + 1};
    static final float[] FLOATS = {0f, -0f, 1f, -1f, 0.5f, -1.5f, 3.99f, 1e10f, -1e10f, 1e20f, -1e20f, 2147483648f, -2147483648f, 9.223372e18f, -9.223372e18f,
        Float.MIN_VALUE, Float.MAX_VALUE, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY, Float.NaN};
    static final double[] DOUBLES = {0, -0.0, 1, -1, 0.1, -2.5, 3.99, 2147483647.0, 2147483648.0, -2147483648.0, -2147483649.0, 1e18, 1e19, -1e19, 9.223372036854775807e18,
        -9.223372036854775808e18, 1e300, Double.MIN_VALUE, Double.MAX_VALUE, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.NaN};

    static int iadd(int a, int b) { return a + b; }
    static int isub(int a, int b) { return a - b; }
    static int imul(int a, int b) { return a * b; }
    static int ilogic(int a, int b) { return (a & b) ^ (a | 0x55aa) ^ (b & 0xfff0) ^ ~a; }
    static int ishift(int a, int b) { return (a << b) ^ (a >> b) ^ (a >>> b); }
    static int ishiftConst(int a) { return (a << 3) + (a >> 5) + (a >>> 7) + (a << 32) + (a >> 33); }
    static int ineg(int a) { return -a; }
    static int idiv7(int a) { return a / 7; }
    static int irem7(int a) { return a % 7; }
    static int idivM3(int a) { return a / -3 + a % -3; }
    static int idiv8(int a) { return a / 8; }
    static int irem8(int a) { return a % 8; }
    static int idiv2(int a) { return a / 2 * 31 + a % 2; }
    static int idivMin(int a) { return a / Integer.MIN_VALUE + a % Integer.MIN_VALUE; }
    static int idivOne(int a) { return a / -1 + a % -1 + a / 1 + a % 1; }
    static int imulConst(int a) { return a * 8 + a * 10 + a * -1 + a * 0 + a * 1000003; }
    static long ladd(long a, long b) { return a + b; }
    static long lsub(long a, long b) { return a - b; }
    static long lmul(long a, long b) { return a * b; }
    static long llogic(long a, long b) { return (a & b) ^ (a | 0x55aa55aa55aaL) ^ (b & -16L) ^ ~a; }
    static long lshift(long a, int b) { return (a << b) ^ (a >> b) ^ (a >>> b); }
    static long ldiv(long a) { return a / 10 + a % 10 + a / 16 * 3 + a % 16 + a / -1 + a / (1L << 40) + a % (1L << 40); }
    static long lmin(long a) { return a / Long.MIN_VALUE + a % Long.MIN_VALUE; }
    static long lmulConst(long a) { return a * 64 + a * 0x123456789L + -a; }
    static float fops(float a, float b) { return (a + b) * (a - b) / b; }
    static float fneg(float a) { return -a; }
    static float frem(float a, float b) { return a % b; }
    static double dops(double a, double b) { return (a + b) * (a - b) / b; }
    static double dneg(double a) { return -a; }
    static double drem(double a, double b) { return a % b; }
    static double dremLive(double a, double b, int i, long l) { double c = a * 2; int j = i * 3; double r = a % b; return r + c + b + j + l; }
    static int i2b(int a) { return (byte) a; }
    static int i2c(int a) { return (char) a; }
    static int i2s(int a) { return (short) a; }
    static byte retByte(int a) { return (byte) (a * 3); }
    static boolean retBool(int a) { return a > 5; }
    static long i2l(int a) { return a; }
    static float i2f(int a) { return a; }
    static double i2d(int a) { return a; }
    static int l2i(long a) { return (int) a; }
    static float l2f(long a) { return a; }
    static double l2d(long a) { return a; }
    static int f2i(float a) { return (int) a; }
    static long f2l(float a) { return (long) a; }
    static double f2d(float a) { return a; }
    static int d2i(double a) { return (int) a; }
    static long d2l(double a) { return (long) a; }
    static float d2f(double a) { return (float) a; }
    static int icmp(int a, int b) { int r = 0; if (a < b) r |= 1; if (a <= b) r |= 2; if (a > b) r |= 4; if (a >= b) r |= 8; if (a == b) r |= 16; if (a != b) r |= 32; if (5 < a) r |= 64; return r; }
    static int lcmp(long a, long b) { int r = 0; if (a < b) r |= 1; if (a <= b) r |= 2; if (a > b) r |= 4; if (a >= b) r |= 8; if (a == b) r |= 16; if (a != b) r |= 32; if (a > 0x100000000L) r |= 64; return r; }
    static int fcmp(float a, float b) { int r = 0; if (a < b) r |= 1; if (a <= b) r |= 2; if (a > b) r |= 4; if (a >= b) r |= 8; if (a == b) r |= 16; if (a != b) r |= 32; if (!(a < b)) r |= 64; if (!(a >= b)) r |= 128; return r; }
    static int dcmp(double a, double b) { int r = 0; if (a < b) r |= 1; if (a <= b) r |= 2; if (a > b) r |= 4; if (a >= b) r |= 8; if (a == b) r |= 16; if (a != b) r |= 32; if (!(a < b)) r |= 64; if (!(a >= b)) r |= 128; return r; }
    static int table(int a) { switch (a) { case 0: return 10; case 1: case 2: case 3: return 20; case 5: return 50; case 7: a++; case 8: return a; default: return -1; } }
    static int lookup(int a) { switch (a) { case Integer.MIN_VALUE: return 1; case -7: return 2; case 128: return 3; case 65536: return 4; case Integer.MAX_VALUE: return 5; default: return 0; } }
    static int switchLoop(int n) { int s = 0; for (int i = 0; i < n; i++) { switch (i % 5) { case 0: s += i; break; case 1: s ^= i; continue; case 3: s -= 7; break; default: s = s * 3 + 1; } s++; } return s; }
    static int ternary(int a, int b, int c) { return (a > b ? a : b) + (b > c ? b * 2 : c - 1) * (a == c ? 1 : 2); }
    static long nested(int n) { long s = 0; for (int i = 0; i < n; i++) for (int j = i; j < n; j++) { if ((i ^ j) % 3 == 0) continue; for (int k = 0; k < 3; k++) s += (long) i * j - k; if (s > 1L << 40) break; } return s; }
    static double dloop(int n) { double x = 0, y = 1; for (int i = 1; i <= n; i++) { x += y / i; y = -y; } return x; }
    static float floop(int n) { float x = 1; do { x = x * 1.0001f + 0.5f; } while (--n > 0); return x; }
    static int swap(int n) { int a = 1, b = 2, c = 3; while (n-- > 0) { int t = a; a = b; b = c; c = t; } return a * 100 + b * 10 + c; }
    static double dswap(int n) { double a = 1, b = 2; while (n-- > 0) { double t = a; a = b; b = t; } return a * 10 + b; }
    static int collatz(int n) { int c = 0; while (n != 1) { n = (n & 1) == 0 ? n >> 1 : 3 * n + 1; c++; } return c; }
    static int endless(int n) { int i = 0; while (true) { i += 3; if (i > n) return i; if ((i & 7) == 5) i++; } }
    static int manyInts(int a, int b, int c, int d, int e, int f, int g, int h, int n) {
        int i = a + b, j = b + c, k = c + d, l = d + e, m = e + f, o = f + g, p = g + h, q = h + a, r = a * c, s = b * d, t = c * e;
        for (int x = 0; x < n; x++) { a += t; b ^= a; c -= b; d += c; e ^= d; f += e; g -= f; h ^= g; i += h; j -= i; k ^= j; l += k; m -= l; o ^= m; p += o; q -= p; r ^= q; s += r; t -= s; }
        return a + b * 3 + c * 5 + d * 7 + e * 11 + f * 13 + g * 17 + h * 19 + i * 23 + j * 29 + k * 31 + l * 37 + m * 41 + o * 43 + p * 47 + q * 53 + r * 59 + s * 61 + t * 67;
    }
    static double manyDoubles(double a, double b, double c, double d, double e, double f, double g, double h, double i, double j, int n) {
        double k = a + 1, l = b + 1, m = c + 1, o = d + 1, p = e + 1, q = f + 1, r = g + 1, s = h + 1, t = i + 1, u = j + 1;
        while (n-- > 0) { a += u * 0.5; b -= a; c += b * 0.25; d -= c; e += d * 0.5; f -= e; g += f * 0.25; h -= g; i += h * 0.5; j -= i; k += j * 0.25; l -= k; m += l * 0.5; o -= m; p += o * 0.25; q -= p; r += q * 0.5; s -= r; t += s * 0.25; u -= t; }
        return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i + 10 * j + k + l + m + o + p + q + r + s + t + u;
    }
    static long mixed(int a, long b, float c, double d, int e, long f, float g, double h, int i, long j, int k, long l) {
        return a + b * 2 + (long) (c * 3) + (long) (d * 4) + e * 5 + f * 6 + (long) (g * 7) + (long) (h * 8) + i * 9 + j * 10 + k * 11 + l * 12;
    }
    static int wide(int n) { int i = 0; for (int j = 0; j < n; j++) i += 1000; return i; }

    static long h, total;
    static boolean print;
    static void add(long v) { h = h * 31 + v; }
    static void add(double v) { add(Double.doubleToLongBits(v)); }
    static void add(float v) { add((long) Float.floatToIntBits(v)); }
    static void done(String what) { if (print) System.out.println(what + " " + h); total = total * 31 + h; h = 0; }

    /** A constant that isn't known to be one before the loop is read. */
    static long constantDividend(int n) {
        long x = Long.MIN_VALUE / 2;
        long sum = 0;
        for (int i = 0; i < n; i++) { sum += i; x = x; }
        return x / 256 + x % 1024 + sum;
    }

    public static void main(String[] args) { print = true; System.out.println(run(2)); }

    /** Enough rounds make every method hot. */
    static long run(int rounds) {
        for (int round = 0; round < rounds; round++) {
            for (int a : INTS) for (int b : INTS) add((long) iadd(a, b)); done("iadd");
            for (int a : INTS) for (int b : INTS) add((long) isub(a, b)); done("isub");
            for (int a : INTS) for (int b : INTS) add((long) imul(a, b)); done("imul");
            for (int a : INTS) for (int b : INTS) add((long) ilogic(a, b)); done("ilogic");
            for (int a : INTS) for (int b : INTS) add((long) ishift(a, b)); done("ishift");
            for (int a : INTS) for (int b : INTS) add((long) icmp(a, b)); done("icmp");
            for (int a : INTS) for (int b : INTS) add((long) ternary(a, b, a ^ b)); done("ternary");
            for (int a : INTS) { add((long) ishiftConst(a)); add((long) ineg(a)); add((long) imulConst(a)); } done("iunary");
            for (int a : INTS) { add((long) idiv7(a)); add((long) irem7(a)); add((long) idivM3(a)); } done("idiv");
            for (int a : INTS) { add((long) idiv8(a)); add((long) irem8(a)); add((long) idiv2(a)); } done("idivPower");
            for (int a : INTS) { add((long) idivMin(a)); add((long) idivOne(a)); } done("idivSpecial");
            for (int a : INTS) { add((long) i2b(a)); add((long) i2c(a)); add((long) i2s(a)); add((long) retByte(a)); add(retBool(a) ? 1L : 0L); } done("narrow");
            for (int a : INTS) { add(i2l(a)); add(i2f(a)); add(i2d(a)); } done("i2x");
            for (int a : INTS) { add((long) table(a)); add((long) lookup(a)); } done("switch");
            for (int a = -2; a < 12; a++) add((long) table(a)); done("table");
            for (long a : LONGS) for (long b : LONGS) { add(ladd(a, b)); add(lsub(a, b)); add(lmul(a, b)); } done("larith");
            for (long a : LONGS) for (long b : LONGS) { add(llogic(a, b)); add((long) lcmp(a, b)); } done("llogic");
            for (long a : LONGS) for (int b : INTS) add(lshift(a, b)); done("lshift");
            for (long a : LONGS) { add(ldiv(a)); add(lmin(a)); add(lmulConst(a)); } done("ldiv");
            for (long a : LONGS) { add((long) l2i(a)); add(l2f(a)); add(l2d(a)); } done("l2x");
            for (float a : FLOATS) for (float b : FLOATS) { add(fops(a, b)); add((long) fcmp(a, b)); add(frem(a, b)); } done("float");
            for (float a : FLOATS) { add(fneg(a)); add((long) f2i(a)); add(f2l(a)); add(f2d(a)); } done("f2x");
            for (double a : DOUBLES) for (double b : DOUBLES) { add(dops(a, b)); add((long) dcmp(a, b)); add(drem(a, b)); add(dremLive(a, b, 3, 4L)); } done("double");
            for (double a : DOUBLES) { add(dneg(a)); add((long) d2i(a)); add(d2l(a)); add(d2f(a)); } done("d2x");
            for (int n = 0; n < 60; n++) { add((long) switchLoop(n)); add(nested(n)); add((long) swap(n)); add(dswap(n)); add((long) endless(n)); } done("loops");
            for (int n = 0; n < 9; n++) add(constantDividend(n)); done("constantDividend");
            for (int n = 0; n < 60; n++) { add(dloop(n)); add(floop(n)); add((long) collatz(n + 1)); add((long) wide(n)); } done("loops2");
            for (int n = 0; n < 40; n++) add((long) manyInts(n, 2, 3, 4, 5, 6, 7, 8, n)); done("manyInts");
            for (int n = 0; n < 40; n++) add(manyDoubles(n, 2, 3, 4, 5, 6, 7, 8, 9, 10, n)); done("manyDoubles");
            for (int n = 0; n < 40; n++) add(mixed(n, 2, 3.5f, 4.5, 5, 6, 7.25f, 8.125, 9, 10, 11, n)); done("mixed");
        }
        return total;
    }
}
