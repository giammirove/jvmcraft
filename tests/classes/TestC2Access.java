/** Index checks, copies of a few elements, and loads without a sign: what C2 makes shorter. */
public class TestC2Access {
    static int at(String s, int i) { try { return s.charAt(i); } catch (StringIndexOutOfBoundsException e) { return e.getMessage().hashCode(); } }
    static int copy(int[] a, int[] b, int i, int j) { try { System.arraycopy(a, i, b, j, 5); return b[j] + b[j + 4]; } catch (ArrayIndexOutOfBoundsException e) { return e.getMessage().hashCode(); } }
    static int over(byte[] a, int i, int j) { System.arraycopy(a, i, a, j, 8); int h = 0; for (byte x : a) h = h * 31 + x; return h; }
    static int sign(byte[] a, int i, int v) { a[i] = (byte) v; return (a[i] & 0xff) + (a[i] & 0x7f) * 3 + a[i] * 5; }
    static int shorts(short[] a, int i, int v) { int x = a[i] & 0xffff; a[i] = (short) v; return x + (a[i] & 0xff0); }
    static long lng(long i, long n) { try { return java.util.Objects.checkIndex(i, n); } catch (IndexOutOfBoundsException e) { return e.getMessage().hashCode(); } }
    static final int[] K = {1, 2, 3, 4, 5}; static int known(int i) { return i >= 0 && i < K.length ? K[i] + K.length : -1; }
    public static void main(String[] z) {
        for (int n = 0; n < 4; n++) { long h = 0; int[] a = new int[20], b = new int[20]; byte[] c = new byte[24]; short[] s = new short[8];
            for (int i = 0; i < 20; i++) a[i] = i * 7; for (int i = 0; i < 24; i++) c[i] = (byte) (i * 11);
            for (int i = 0; i < 20000; i++) { h = h * 31 + at("abc\u00e9\u1234x", i % 6); h = h * 31 + at("abcdef", i % 6); h = h * 31 + copy(a, b, i % 15, i * 3 % 15); h = h * 31 + copy(a, a, i % 15, i * 3 % 15);
                h = h * 31 + over(c, i % 16, i * 5 % 16); h = h * 31 + sign(c, i % 24, i); h = h * 31 + shorts(s, i % 8, i * 77); h = h * 31 + lng(i % 9, 9); h = h * 31 + known(i % 8 - 1); }
            for (int i = -2; i < 25; i++) { h = h * 31 + at("abcdef", i); h = h * 31 + copy(a, b, i, 3); h = h * 31 + copy(a, b, 3, i); h = h * 31 + lng(i, 9); h = h * 31 + lng(i, -3); }
            System.out.println("idx " + h); }
    }
}
