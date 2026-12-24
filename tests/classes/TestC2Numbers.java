/** Methods of numbers that C2 has instructions for, with values that it knows and that it doesn't. */
public class TestC2Numbers {
    static int leading(int x) { return Integer.numberOfLeadingZeros(x); }
    static int leading(long x) { return Long.numberOfLeadingZeros(x); }
    static int trailing(int x) { return Integer.numberOfTrailingZeros(x); }
    static int trailing(long x) { return Long.numberOfTrailingZeros(x); }
    static int count(int x) { return Integer.bitCount(x); }
    static int count(long x) { return Long.bitCount(x); }
    static int reverse(int x) { return Integer.reverseBytes(x); }
    static long reverse(long x) { return Long.reverseBytes(x); }
    static char reverse(char x) { return Character.reverseBytes(x); }
    static short reverse(short x) { return Short.reverseBytes(x); }
    static int abs(int x) { return Math.abs(x); }
    static long abs(long x) { return Math.abs(x); }
    static float abs(float x) { return Math.abs(x); }
    static double abs(double x) { return Math.abs(x); }
    static int absPlus(int x) { return Math.abs(x) + x; }
    static boolean absBelow(short x) { return Math.abs(x) <= 32768; }
    static int min(int x, int y) { return Math.min(x, y); }
    static int max(int x, int y) { return Math.max(x, y); }
    static int swapped(int x, int y) { return Math.max(y, x) - Math.min(y, x) + y; }
    static long min(long x, long y) { return Math.min(x, y); }
    static long max(long x, long y) { return Math.max(x, y); }
    static int same(int x) { return Math.max(x, x) ^ Math.min(x, x); }
    static int clamp(int x) { return Math.max(0, Math.min(x, 100)); }
    static boolean clamped(int x) { int y = Math.max(0, Math.min(x, 100)); return y >= 0 && y <= 100; }
    static long clamp(long x) { return Math.min(1L << 33, Math.max(x, -5)); }
    static double floor(double x) { return Math.floor(x); }
    static double ceil(double x) { return Math.ceil(x); }
    static double rint(double x) { return Math.rint(x); }
    static double roundings(double x, double y) { return Math.floor(x) + Math.ceil(y) * Math.rint(x * y); }
    static int constants() {
        return Integer.numberOfLeadingZeros(5) + Long.numberOfLeadingZeros(5) * 3 + Integer.numberOfTrailingZeros(0) * 5 + Long.numberOfTrailingZeros(0) * 7
            + Integer.bitCount(-1) * 11 + Long.bitCount(-1) * 13 + Integer.reverseBytes(1) + Short.reverseBytes((short) 0x80) + Character.reverseBytes('\u0080')
            + Math.abs(Integer.MIN_VALUE) + (int) Math.rint(2.5) * 17 + (int) Math.floor(-0.5) * 19 + (int) (1 / Math.ceil(-0.5));
    }

    static final long[] LONGS = {0, 1, -1, 2, 7, -8, 31, 100, 65536, Integer.MAX_VALUE, Integer.MIN_VALUE, 1L << 40, Long.MAX_VALUE, Long.MIN_VALUE, 0x0123456789abcdefL};
    static final double[] DOUBLES = {0.0, -0.0, 0.5, -0.5, 1.5, 2.5, -2.5, 1e10 + 0.25, 1e300, Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.MIN_VALUE};

    static long round(int i, int j) {
        long l = LONGS[i % LONGS.length] + (i & 64), m = LONGS[j % LONGS.length];
        int x = (int) l, y = (int) m;
        double d = DOUBLES[i % DOUBLES.length], e = DOUBLES[j % DOUBLES.length];
        long h = leading(x) + 3L * leading(l) + 5L * trailing(x) + 7L * trailing(l) + 11L * count(x) + 13L * count(l);
        h = h * 31 + reverse(x);
        h = h * 31 + reverse(l);
        h = h * 31 + reverse((char) x) + 3 * reverse((short) x);
        h = h * 31 + abs(x) + 3 * abs(l) + Float.floatToIntBits(abs((float) d)) + Double.doubleToLongBits(abs(d));
        h = h * 31 + absPlus(x) + (absBelow((short) x) ? 1 : 0);
        h = h * 31 + min(x, y) + 3 * max(x, y) + 5 * swapped(x, y) + 7 * min(l, m) + 11 * max(l, m) + same(x);
        h = h * 31 + clamp(x) + 3 * clamp(l) + (clamped(x) ? 1 : 0);
        h = h * 31 + Double.doubleToLongBits(floor(d)) + 3 * Double.doubleToLongBits(ceil(d)) + 5 * Double.doubleToLongBits(rint(d));
        return h * 31 + Double.doubleToLongBits(roundings(d, e)) + constants();
    }

    public static void main(String[] args) {
        for (int n = 0; n < 5; n++) {
            long h = 0;
            for (int i = 0; i < 30_000; i++) h = h * 1_000_003 + round(i, i / 13);
            System.out.println("numbers: " + h);
        }
    }
}
