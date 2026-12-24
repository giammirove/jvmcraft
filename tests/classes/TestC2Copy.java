import java.util.Arrays;

/** System.arraycopy where the compiler knows the arrays, and where it doesn't. */
public class TestC2Copy {
    static final int[] BOUNDS = {0, 1, 2, 7, 8, 16, 17, -1, Integer.MIN_VALUE, Integer.MAX_VALUE};
    static StringBuilder out = new StringBuilder();
    static int hash = 7;

    static void bytes(byte[] a, int i, byte[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void chars(char[] a, int i, char[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void ints(int[] a, int i, int[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void longs(long[] a, int i, long[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void doubles(double[] a, int i, double[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void objects(Object[] a, int i, Object[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void strings(String[] a, int i, Object[] b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static void any(Object a, int i, Object b, int j, int n) { System.arraycopy(a, i, b, j, n); }
    static int constant(int[] a) { int[] b = new int[8]; System.arraycopy(a, 3, b, 1, 4); return b[1] * 31 + b[4]; }

    interface Copy { void run(int i, int j, int n); }
    static void attempt(Copy c, Object after) {
        for (int i : BOUNDS) for (int j : BOUNDS) for (int n : BOUNDS) {
            try { c.run(i, j, n); } catch (RuntimeException e) {
                hash = hash * 31 + e.getClass().getName().hashCode() + String.valueOf(e.getMessage()).replaceAll("@[0-9a-f]+", "").hashCode();
            }
            hash = hash * 31 + (after instanceof byte[] a ? Arrays.hashCode(a) : after instanceof char[] a ? Arrays.hashCode(a) : after instanceof int[] a ? Arrays.hashCode(a)
                : after instanceof long[] a ? Arrays.hashCode(a) : after instanceof double[] a ? Arrays.hashCode(a) : Arrays.hashCode((Object[]) after));
        }
    }

    static void round() {
        byte[] b = new byte[16], b2 = new byte[17]; char[] c = new char[16], c2 = new char[9]; int[] x = new int[16], x2 = new int[16];
        long[] l = new long[16], l2 = new long[8]; double[] d = new double[16], d2 = new double[16];
        String[] s = new String[16], s2 = new String[16]; Object[] o = new Object[16]; Integer[] boxes = new Integer[16];
        for (int i = 0; i < 16; i++) { b[i] = (byte) (i * 37); c[i] = (char) (i * 7919); x[i] = i * 0x01234567; l[i] = i * 0x0123456789abcdefL; d[i] = i / 3.0; s[i] = "s" + i; o[i] = i % 3 == 0 ? (Object) s[i] : null; boxes[i] = i; }
        attempt((i, j, n) -> bytes(b, i, b2, j, n), b2);
        attempt((i, j, n) -> bytes(b, i, b, j, n), b);
        attempt((i, j, n) -> chars(c, i, c2, j, n), c2);
        attempt((i, j, n) -> ints(x, i, x2, j, n), x2);
        attempt((i, j, n) -> ints(x, i, x, j, n), x);
        attempt((i, j, n) -> longs(l, i, l2, j, n), l2);
        attempt((i, j, n) -> doubles(d, i, d2, j, n), d2);
        attempt((i, j, n) -> objects(o, i, o, j, n), o);
        attempt((i, j, n) -> objects(s, i, o, j, n), o);
        attempt((i, j, n) -> objects(o, i, s2, j, n), s2);      // ArrayStoreException, or not
        attempt((i, j, n) -> objects(boxes, i, s2, j, n), s2);
        attempt((i, j, n) -> strings(s, i, o, j, n), o);
        attempt((i, j, n) -> any(x, i, l, j, n), l);            // of different types
        attempt((i, j, n) -> any("no array", i, l, j, n), l);
        attempt((i, j, n) -> ints(null, i, x, j, n), x);
        attempt((i, j, n) -> ints(x, i, null, j, n), x);
        hash = hash * 31 + constant(x);
    }

    public static void main(String[] args) {
        for (int i = 0; i < 8; i++) { round(); if (i % 2 == 0) out.append(i).append(' ').append(hash).append('\n'); }
        System.out.print(out.append(hash).append('\n'));
    }
}
