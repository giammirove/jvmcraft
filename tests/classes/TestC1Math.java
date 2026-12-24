/**
 * Methods of Math, Float and Double that are intrinsics. sin, exp and the like can differ
 * in the last bit from JVM to JVM, so only a float of them counts, or exact cases. Prints
 * the same with every JVM.
 */
public class TestC1Math {
    static final double[] VALUES = {0, -0.0, 1, -1, 2, -2.5, 0.5, 3, 1e-310, 1e300, -1e18, Math.PI, Double.MIN_VALUE, Double.MAX_VALUE,
        Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY};

    static long bits(double d) { return Double.doubleToLongBits(d); }
    static long roots(double x, double y) {
        double r = Math.sqrt(x) + StrictMath.sqrt(y) * Math.sqrt(x * x + y * y);
        return bits(r) ^ bits(Math.sqrt(2.25)) + bits(Math.abs(x)) * 7 + Float.floatToIntBits(Math.abs((float) y));
    }
    static long raw(double x, int i) {
        float f = Float.intBitsToFloat(Float.floatToRawIntBits((float) x) ^ i << 3);
        double d = Double.longBitsToDouble(Double.doubleToRawLongBits(x) + i);
        return Float.floatToRawIntBits(f) * 31L + Double.doubleToRawLongBits(d) + Float.floatToRawIntBits(1.5f) + Double.doubleToRawLongBits(-0.0);
    }
    static long functions(double x) {
        double keep = x * 3, small = x % 10;
        float a = (float) Math.sin(small), b = (float) Math.cos(small), c = (float) Math.exp(small), d = (float) Math.log(Math.abs(x)), e = (float) Math.log10(Math.abs(x));
        return Float.floatToIntBits(a + b) * 3L + Float.floatToIntBits(c) * 5L + Float.floatToIntBits(d) * 7L + Float.floatToIntBits(e) + bits(keep);
    }
    static long powers(double x, double y) { return bits(Math.pow(x, y) + 0.0 * x) + Float.floatToIntBits((float) Math.pow(Math.abs(x % 7), 0.5)); }

    static long digest(int n) {
        long sum = 0;
        for (int i = 0; i < n; i++) {
            double x = VALUES[i % VALUES.length], y = VALUES[i * 7 / VALUES.length % VALUES.length];
            sum = sum * 31 + roots(x, y);
            sum = sum * 31 + raw(i * 0.37 - 100, i);
            sum = sum * 31 + functions(i % 3 == 0 ? x : i * 0.01 + 0.5);
            // Exact ones only.
            sum = sum * 31 + powers(i % 9 - 4, i % 5) + powers(i % 3 - 1, y);
        }
        return sum;
    }

    public static void main(String[] args) {
        for (double x : VALUES) {
            StringBuilder b = new StringBuilder("pow " + x + ":");
            for (double y : new double[] {0, 1, -1, 2, Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY}) b.append(' ').append(Math.pow(x, y));
            System.out.println(b.append(" sqrt ").append(Math.sqrt(x)));
        }
        for (int n : new int[] {17, 100, 1000, 5000}) System.out.println(digest(n));
    }
}
