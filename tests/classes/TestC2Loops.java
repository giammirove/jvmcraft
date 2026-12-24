import java.util.Arrays;
import java.util.function.IntSupplier;

/** Loops that the compiler takes apart: checks before them, first iterations, and copies of their bodies. */
public class TestC2Loops {
    static final int[] COUNTS = {-5, 0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 34, 63, 64, 65, 100};
    static int[] small;
    static int result;
    int field;
    volatile Object shared = "x";

    static int sum(int[] a) { int s = 0; for (int i = 0; i < a.length; i++) s += a[i]; return s; }
    static int up(int[] a, int n) { int s = 0; for (int i = 0; i < n; i++) s = s * 3 + a[i]; return s; }
    static int down(int[] a, int n) { int s = 0; for (int i = n; --i >= 0;) s = s * 3 + a[i]; return s; }
    static int step(int[] a, int from, int n, int k) { int s = 0; for (int i = from; i <= n; i += 3) s = s * 5 + a[2 * i + k]; return s; }
    static int unchanged(TestC2Loops o, int n) { int s = 0; for (int i = 0; i < n; i++) s += o.field ^ i; return s; }
    static int leaves(int[] a, int n, int x) {
        int s = 0;
        for (int i = 0; i < n; i++) { s = s * 3 + a[i]; if (s == x) break; if ((s & 63) == 5) return s + i; }
        return s;
    }
    static void fill(int[] a, int n) { for (int i = 0; i < n; i++) a[i] = i * i; }
    /** Each iteration reads what the one before it has written. */
    static void carry(int[] a, int n) { for (int i = 1; i < n; i++) a[i] += a[i - 1] * 3; }

    /** The variables of one iteration are others in the next. */
    static double swap(double x, double y, double z, int n) {
        for (int i = 0; i < n; i++) { double t = z; z = y; y = t; t = x; x = z; z = t; }
        return x * 10000 + y * 100 + z;
    }
    /** What the last iteration has loaded is only used behind the loop. */
    static Object last(TestC2Loops o, int n) { Object v = null; for (int i = 0; i < n; i++) v = o.shared; return v; }
    /** A load between two stores to other elements. */
    static void readAndClear() {
        int[] a = small;
        int s = 0;
        for (int i = 2, n = 0; i <= 8 && n < 12; i += 3, n++) if (i < 8) { s = s * 31 + a[i]; a[i & 7] = 0; }
        result += s;
    }

    /** Without the message, which HotSpot leaves out where an exception is thrown often. */
    static String attempt(IntSupplier s) {
        try { return " " + s.getAsInt(); } catch (RuntimeException e) { return " " + e.getClass().getSimpleName(); }
    }

    static String round() {
        StringBuilder out = new StringBuilder();
        int[] a = new int[100];
        for (int i = 0; i < a.length; i++) a[i] = i * 7;
        TestC2Loops o = new TestC2Loops();
        o.field = 5;
        out.append(sum(a));
        for (int n : COUNTS) {
            out.append(" ").append(up(a, n)).append(attempt(() -> down(a, n))).append(" ").append(unchanged(o, n));
            out.append(" ").append(leaves(a, n, 210)).append(" ").append(swap(1, 2, 3, n)).append(" ").append(last(o, n));
            int[] b = new int[100];
            fill(b, n);
            carry(b, n);
            out.append(" ").append(Arrays.hashCode(b));
        }
        for (int n : new int[] {101, Integer.MAX_VALUE}) {
            out.append(attempt(() -> up(a, n))).append(attempt(() -> down(a, n))).append(attempt(() -> leaves(a, n, 1)));
            int[] b = new int[100];
            out.append(attempt(() -> { fill(b, n); return 0; })).append(" ").append(Arrays.hashCode(b));
        }
        out.append(attempt(() -> up(null, 0))).append(attempt(() -> up(null, 1))).append(attempt(() -> unchanged(null, 0))).append(attempt(() -> unchanged(null, 1)));
        for (int k = -1; k < 3; k++) for (int from = -2; from < 3; from++) {
            int k2 = k, from2 = from;
            out.append(attempt(() -> step(a, from2, 48, k2))).append(attempt(() -> step(a, from2, 60, k2)));
        }
        out.append(attempt(() -> step(a, Integer.MAX_VALUE - 4, Integer.MAX_VALUE - 3, 5)));
        small = new int[] {1, 2, 3, 4, 5, 6, 7, 8};
        result = 0;
        readAndClear();
        return out.append(" ").append(result).append(Arrays.toString(small)).toString();
    }

    static class Counted { short s; volatile long v = 5; }
    static Counted counted = new Counted();
    static int[] cells = new int[8];
    static Object[] others = new Object[2];
    static int lengthOf(long[] a, Object[] b, byte[] c) { return a.length; }
    /** The next iteration starts on the way back, also on that from the main loop to the one behind it. */
    static int startsOnTheWayBack(Counted c) {
        int i = 9;
        do {
            try { } finally { c.s = (short) (((int) c.s) + (1000003)); }
            switch (((-13) - (-13)) & 7) {
                default: cells[(-(255)) & 7] = (((int) (new byte[8])[(1000003) & 7]) >>> lengthOf((new long[8]), others, (new byte[8])));
            }
            (new long[8])[((1000003) | (-13)) & 7] = (((long) counted.v) / ((((0L) == (Long.MIN_VALUE)) ? (Long.MIN_VALUE) : (-1L)) | 1));
        } while (--i > 0);
        return c.s;
    }

    static Object[] left;
    /** What is stored on the way out doesn't need the loop, and each copy of the loop has the way. */
    static int leaves(Object[] given, int from) {
        int s = 0;
        for (int i = from; i < 4; i++) {
            if (given != null) s += i;
            else { left = given; left[i & 7] = "never"; }
        }
        return s;
    }
    static String leaving() {
        left = new Object[1];
        String way = attempt(() -> leaves(null, -20));
        counted.s = 0;
        for (int n = 0; n < 3; n++) way += " " + startsOnTheWayBack(counted);
        return way + (left == null) + leaves(new Object[1], -20);
    }

    static int changes, seen;
    static int[] kept = {5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15};
    /** Like ArrayList.forEach: the test that ends the loop isn't the first one. */
    static int each(int[] all, int size, int stopsAt) {
        int expected = changes, s = 0;
        for (int i = 0; changes == expected && i < size; i++) { s = s * 31 + all[i]; if (i == stopsAt) changes++; }
        return changes == expected ? s : -s;
    }
    /** With loads and stores before the test, whose values are needed behind it and behind the loop. */
    static int before(int[] all, int size) {
        int i = 0, s = 0, last;
        while (true) {
            last = seen;
            seen = last * 3 + i;
            if (seen == -1) return -2;
            if (i >= size) break;
            s += last ^ all[i];
            all[i] = s + seen;
            i++;
        }
        return s * 31 + last + seen;
    }
    static String rotated() {
        StringBuilder out = new StringBuilder();
        for (int size = -1; size < 13; size++) {
            int n = size;
            out.append(attempt(() -> each(kept, n, 20))).append(' ').append(attempt(() -> each(kept, n, 3))).append(' ');
            int[] all = kept.clone();
            seen = size;
            out.append(attempt(() -> before(all, n))).append(Arrays.hashCode(all)).append(' ');
        }
        return out.toString();
    }

    float once = 1.5f;
    static TestC2Loops holder = new TestC2Loops();
    static double written;
    static int second(double[] a, long[] b) { return 2; }
    /** Each iteration writes the field twice, and could leave compiled code in between. */
    static void writeTwice(short[] a, double[] d, byte[] b) {
        byte[] c = b;
        try {
            for (int i = 0; i < 3; i++) {
                written = holder.once;
                if (a[7] != c.length) c = b;
                written = d[second(new double[8], new long[8]) & 7];
            }
        } catch (RuntimeException e) { }
    }
    static String written() { writeTwice(new short[8], new double[] {1, 2, 3, 4, 5, 6, 7, 8}, new byte[4]); return "written " + written; }

    public static void main(String[] args) {
        String first = round();
        System.out.println(first);
        for (int i = 0; i < 3000; i++) if (!round().equals(first)) { System.out.println("round " + i + ": " + round()); return; }
        String left = leaving();
        for (int i = 0; i < 20000; i++) if (!leaving().equals(left)) { System.out.println("leaving " + i); return; }
        String rotated = rotated();
        System.out.println(rotated);
        for (int i = 0; i < 10000; i++) if (!rotated().equals(rotated)) { System.out.println("rotated " + i + ": " + rotated()); return; }
        String written = written();
        System.out.println(written);
        for (int i = 0; i < 20000; i++) if (!written().equals(written)) { System.out.println("written " + i + ": " + written()); return; }
        System.out.println("the same each time " + left);
    }
}
