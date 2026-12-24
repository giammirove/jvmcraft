/** Leaf methods called from hot loops, for the calling convention of compiled code. */
public class TestCompiledCalls {
    static int add(int a, int b) { return a + b; }
    static int ninth(long a, int b, double c, int d, int e, long f, int g, int h, int i) { return i; }
    static double lastDouble(double a, float b, double c, double d, double e, double f, double g, double h, double i) { return i; }
    static float secondFloat(int a, float b) { return b; }
    static long secondLong(double a, long b) { return b; }
    final Object self(int unused) { return this; }

    static int run() {
        TestCompiledCalls o = new TestCompiledCalls();
        for (int i = 0; i < 200000; i++) {
            if (add(i, -7) != i - 7) return 1;
            if (ninth(1L << 40, 2, 3.0, 4, 5, 6L, 7, 8, -i) != -i) return 2;
            if (lastDouble(1, 2, 3, 4, 5, 6, 7, 8, i + 0.5) != i + 0.5) return 3;
            if (secondFloat(i, i * 0.5f) != i * 0.5f) return 4;
            if (secondLong(i, -1L - i) != -1L - i) return 5;
            if (o.self(i) != o) return 6;
        }
        return 0;
    }
}
