import java.util.Arrays;

/** Neighbouring elements that are stored one by one: constants, the parts of a number, and what only looks so. */
public class TestMergedStores {
    static void constants(byte[] b, int i) { b[i] = 't'; b[i + 1] = 'r'; b[i + 2] = -1; b[i + 3] = 'e'; }
    static void zeros(char[] c) { if (c.length < 8) return; c[4] = 0; c[5] = 0; c[6] = 0; c[7] = 9; }
    static void five(byte[] b, int i) { if (i < 0 || i > b.length - 5) return; b[i] = 1; b[i + 1] = 2; b[i + 2] = 3; b[i + 3] = 4; b[i + 4] = 5; }
    static void ints(int[] a, long v) { a[0] = (int) v; a[1] = (int) (v >> 32); }
    static void little(byte[] b, int v) { if (b.length < 8) return; b[0] = (byte) v; b[1] = (byte) (v >> 8); b[2] = (byte) (v >> 16); b[3] = (byte) (v >>> 24); }
    static void little(byte[] b, long v) {
        if (b.length < 8) return;
        b[0] = (byte) v; b[1] = (byte) (v >> 8); b[2] = (byte) (v >> 16); b[3] = (byte) (v >> 24);
        b[4] = (byte) (v >> 32); b[5] = (byte) (v >> 40); b[6] = (byte) (v >> 48); b[7] = (byte) (v >>> 56);
    }
    static void big(byte[] b, int v) { if (b.length < 8) return; b[3] = (byte) v; b[2] = (byte) (v >> 8); b[1] = (byte) (v >> 16); b[0] = (byte) (v >>> 24); }
    static void upper(byte[] b, int v) { if (b.length < 8) return; b[4] = (byte) (v >> 16); b[5] = (byte) (v >> 24); }
    static void chars(char[] c, int v, long w) { if (c.length < 8) return; c[0] = (char) v; c[1] = (char) (v >> 16); c[2] = (char) w; c[3] = (char) (w >> 16); }
    static void gap(byte[] b, int v) { if (b.length < 8) return; b[0] = (byte) v; b[2] = (byte) (v >> 8); b[4] = (byte) v; b[5] = (byte) (v >> 7); }
    static void backwards(byte[] b, int v) { if (b.length < 8) return; b[1] = (byte) (v >> 8); b[0] = (byte) v; }
    static int between(byte[] b, int v) { if (b.length < 8) return 0; b[0] = (byte) v; int seen = b[1]; b[1] = (byte) (v >> 8); return seen + b[0]; }
    static int after(byte[] b, int v) { if (b.length < 8) return 0; b[6] = (byte) v; b[7] = (byte) (v >> 8); return b[6] * 1000 + b[7]; }
    static void twoArrays(byte[] a, byte[] b, int v) { if (a.length < 8 || b.length < 8) return; a[0] = (byte) v; b[1] = (byte) (v >> 8); a[1] = 3; b[0] = 4; }
    static int loop(byte[] b, int v) { int i = 0; for (; i + 3 < b.length; i += 4) { b[i] = (byte) v; b[i + 1] = (byte) (v >> 8); b[i + 2] = (byte) (v >> 16); b[i + 3] = (byte) (v >> 24); v += 7; } return i; }

    static int digest() {
        int h = 0;
        for (int k = 0; k < 20_000; k++) {
            int v = k * 0x9e3779b9;
            long w = v * 0x5851f42d4c957f2dL;
            byte[] b = new byte[8 + k % 9], d = b.clone();
            char[] c = new char[8];
            int[] a = new int[2 + k % 2];
            constants(b, k % 5); h = 31 * h + Arrays.hashCode(b);
            zeros(c); chars(c, v, w); h = 31 * h + Arrays.hashCode(c);
            five(b, k % 13 - 1); h = 31 * h + Arrays.hashCode(b);
            ints(a, w); h = 31 * h + Arrays.hashCode(a);
            little(b, v); h = 31 * h + Arrays.hashCode(b);
            little(b, w); h = 31 * h + Arrays.hashCode(b);
            big(b, v); upper(b, v); h = 31 * h + Arrays.hashCode(b);
            gap(b, v); h = 31 * h + Arrays.hashCode(b);
            backwards(b, v + 1); h = 31 * h + between(b, v + 2) + after(b, v + 3);
            twoArrays(b, d, v); h = 31 * h + Arrays.hashCode(b) + 7 * Arrays.hashCode(d);
            twoArrays(d, d, v); h = 31 * h + loop(b, v) + Arrays.hashCode(d);
            h = 31 * h + Arrays.hashCode(b) + ("" + v + (k % 2 == 0) + null + (k & 7) + w).hashCode();
        }
        return h;
    }

    public static void main(String[] args) {
        for (int i = 0; i < 10; i++) System.out.println(digest());
        byte[] small = new byte[3];
        for (int i = 0; i < 3; i++) {
            Arrays.fill(small, (byte) 0);
            try { constants(small, i); } catch (ArrayIndexOutOfBoundsException e) { System.out.println(Arrays.toString(small)); }
        }
    }
}
