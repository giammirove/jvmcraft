/** Null and range checks of arrays from before a loop, and constants that are only known to be stable. */
public class TestChecksInLoops {
    static double relax(double[][] g, int from, int to) {
        double sum = 0;
        for (int i = 1; i < g.length - 1; i++) {
            double[] row = g[i], above = g[i - 1], below = g[i + 1];
            for (int j = from; j < to; j++) {
                row[j] = 0.25 * (above[j] + below[j] + row[j - 1] + row[j + 1]);
                sum += row[j];
            }
        }
        return sum;
    }

    /** The array changes in the loop, but not always. */
    static int switching(int[] a, int[] b, int n, int at) {
        int[] now = a;
        int sum = 0;
        for (int i = 0; i < n; i++) {
            if (i == at) now = b;
            sum += now[i] * 3;
        }
        return sum;
    }

    /** Two that take turns. */
    static int swapping(int[] a, int[] b, int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            sum = sum * 31 + a[i];
            int[] t = a;
            a = b;
            b = t;
        }
        return sum;
    }

    static int casting(Object o, int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            sum += ((int[]) o)[i];
            if (o instanceof int[] a) sum ^= a.length;
        }
        return sum;
    }

    static String joined(int i, long l, Object o, String s) {
        return "<" + i + ", " + l + "|" + o + "\u00e9" + s + ">" + (char) ('a' + i % 26);
    }

    static String wide(int i, String s) { return "\u4e2d" + i + s + "\u6587" + i % 7; }

    interface Test { Object run(); }

    static void report(String name, Test test) {
        Object result;
        try {
            result = test.run();
        } catch (RuntimeException e) {
            result = e.getClass().getName(); // HotSpot leaves out the message of frequent ones
        }
        System.out.println(name + " " + result);
    }

    static double[][] grid(int rows, int columns) {
        double[][] g = new double[rows][columns];
        for (int i = 0; i < rows; i++) for (int j = 0; j < columns; j++) g[i][j] = (i * 31 + j * 17) % 11;
        return g;
    }

    public static void main(String[] args) {
        int[] a = new int[1000], b = new int[1000];
        for (int i = 0; i < a.length; i++) { a[i] = i * 7; b[i] = i ^ 0x55; }
        for (int round = 0; round < 3; round++) {
            double sum = 0;
            int number = 0, hash = 0;
            for (int i = 0; i < 6000; i++) {
                sum += relax(grid(6, 20), 1, 19);
                number += switching(a, b, 100 + i % 50, i % 200) + swapping(a, b, i % 90) + casting(a, i % 80);
                hash = hash * 31 + joined(i, i * 1_000_000_007L, i % 3 == 0 ? null : i, "x" + i % 10).hashCode() + wide(i, "s").hashCode();
            }
            System.out.println(sum + " " + number + " " + hash);

            report("missing row", () -> { double[][] g = grid(6, 20); g[4] = null; return relax(g, 1, 19); });
            report("missing row, empty loop", () -> { double[][] g = grid(6, 20); g[4] = null; return relax(g, 5, 5); });
            double[][] ragged = grid(6, 20);
            ragged[3] = new double[12];
            report("short row", () -> relax(ragged, 1, 19));
            report("what it changed", () -> java.util.Arrays.deepHashCode(ragged));
            report("before the start", () -> relax(grid(6, 20), 0, 19));
            report("to null", () -> switching(a, null, 100, 60));
            report("never to null", () -> switching(a, null, 100, 100));
            report("to a short one", () -> switching(a, new int[70], 100, 60));
            report("swapping with null", () -> swapping(a, null, 50));
            report("swapping once", () -> swapping(a, null, 1));
            report("casting null", () -> casting(null, 5));
            report("casting another", () -> casting(new int[3], 5));
            report("text", () -> joined(-5 + 26, Long.MIN_VALUE, new StringBuilder("sb"), null) + wide(Integer.MIN_VALUE, ""));
        }
    }
}
