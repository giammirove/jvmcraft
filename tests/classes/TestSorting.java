import java.util.Arrays;
import java.util.Random;

/** Sorts arrays of all lengths and kinds of contents: C2 calls functions with vectors for a part of it. */
public class TestSorting {
    static int[] ints(Random r, int n, int kind) {
        int[] a = new int[n];
        for (int i = 0; i < n; i++) a[i] = switch (kind) {
            case 0 -> r.nextInt();
            case 1 -> r.nextInt(5);
            case 2 -> i;
            case 3 -> n - i;
            case 4 -> i % 17 == 0 ? Integer.MIN_VALUE : Integer.MAX_VALUE - (i & 3);
            default -> i ^ 21;
        };
        return a;
    }
    static float number(int v) { return switch (v & 31) { case 0 -> Float.NaN; case 1 -> -0.0f; case 2 -> 0.0f; case 3 -> Float.NEGATIVE_INFINITY; case 4 -> Float.POSITIVE_INFINITY; default -> v * 0.37f; }; }

    public static void main(String[] args) {
        Random r = new Random(42);
        long ints = 0, longs = 0, floats = 0, doubles = 0, others = 0, parts = 0;
        int wrong = 0;
        for (int round = 0; round < 9; round++) for (int kind = 0; kind < 6; kind++) for (int n = 0; n < 1500; n += n < 80 ? 1 : 97) {
            int[] a = ints(r, n, kind), part = a.clone();
            long[] l = new long[n]; float[] f = new float[n]; double[] d = new double[n]; short[] s = new short[n]; char[] c = new char[n];
            for (int i = 0; i < n; i++) { l[i] = a[i] * 4_000_000_007L; f[i] = number(a[i]); d[i] = number(a[i] * 7); s[i] = (short) a[i]; c[i] = (char) a[i]; }
            int from = n / 5, to = n - n / 7;
            Arrays.sort(part, from, to); parts = parts * 31 + Arrays.hashCode(part);
            Arrays.sort(a); Arrays.sort(l); Arrays.sort(f); Arrays.sort(d); Arrays.sort(s); Arrays.sort(c);
            for (int i = 1; i < n; i++) if (a[i - 1] > a[i] || l[i - 1] > l[i] || Float.compare(f[i - 1], f[i]) > 0 || Double.compare(d[i - 1], d[i]) > 0) wrong++;
            ints = ints * 31 + Arrays.hashCode(a); longs = longs * 31 + Arrays.hashCode(l);
            floats = floats * 31 + Arrays.hashCode(f); doubles = doubles * 31 + Arrays.hashCode(d);
            others = others * 31 + Arrays.hashCode(s) + Arrays.hashCode(c);
        }
        System.out.println(ints + " " + longs + " " + floats + " " + doubles + " " + others + " " + parts + " wrong " + wrong);
        int[] large = ints(r, 1_000_000, 0);
        Arrays.sort(large);
        System.out.println(Arrays.hashCode(large));
        try { Arrays.sort((int[]) null); } catch (NullPointerException e) { System.out.println("null"); }
        try { Arrays.sort(large, 5, 2_000_000); } catch (ArrayIndexOutOfBoundsException e) { System.out.println(e.getMessage()); }
    }
}
