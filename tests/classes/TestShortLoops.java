/** Loops with a known, small number of iterations, which vectors do without a loop for the rest. */
public class TestShortLoops {
    static void fill2(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 2; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 2; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 2; i++) n[at + i] = v + i;
        for (int i = 0; i < 2; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 2; i++) f[at + i] = v;
        for (int i = 0; i < 2; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce2(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 2; i++) sum += n[at + i];
        for (int i = 0; i < 2; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 2; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 2; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 2; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift2(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 2; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 2; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 2; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 2; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 2; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 2; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 2 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 2; i += 2) n[i] = i;
        for (int i = 2 - 1; i >= 0; i--) l[i] += i;
    }
    static int last2(int[] n, int at) {
        int i = at;
        for (; i < at + 2; i++) n[i] = 9;
        int j = 0;
        for (; j < 2; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill3(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 3; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 3; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 3; i++) n[at + i] = v + i;
        for (int i = 0; i < 3; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 3; i++) f[at + i] = v;
        for (int i = 0; i < 3; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce3(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 3; i++) sum += n[at + i];
        for (int i = 0; i < 3; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 3; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 3; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 3; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift3(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 3; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 3; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 3; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 3; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 3; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 3; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 3 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 3; i += 2) n[i] = i;
        for (int i = 3 - 1; i >= 0; i--) l[i] += i;
    }
    static int last3(int[] n, int at) {
        int i = at;
        for (; i < at + 3; i++) n[i] = 9;
        int j = 0;
        for (; j < 3; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill4(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 4; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 4; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 4; i++) n[at + i] = v + i;
        for (int i = 0; i < 4; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 4; i++) f[at + i] = v;
        for (int i = 0; i < 4; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce4(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 4; i++) sum += n[at + i];
        for (int i = 0; i < 4; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 4; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 4; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 4; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift4(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 4; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 4; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 4; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 4; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 4; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 4; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 4 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 4; i += 2) n[i] = i;
        for (int i = 4 - 1; i >= 0; i--) l[i] += i;
    }
    static int last4(int[] n, int at) {
        int i = at;
        for (; i < at + 4; i++) n[i] = 9;
        int j = 0;
        for (; j < 4; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill6(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 6; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 6; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 6; i++) n[at + i] = v + i;
        for (int i = 0; i < 6; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 6; i++) f[at + i] = v;
        for (int i = 0; i < 6; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce6(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 6; i++) sum += n[at + i];
        for (int i = 0; i < 6; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 6; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 6; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 6; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift6(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 6; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 6; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 6; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 6; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 6; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 6; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 6 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 6; i += 2) n[i] = i;
        for (int i = 6 - 1; i >= 0; i--) l[i] += i;
    }
    static int last6(int[] n, int at) {
        int i = at;
        for (; i < at + 6; i++) n[i] = 9;
        int j = 0;
        for (; j < 6; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill8(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 8; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 8; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 8; i++) n[at + i] = v + i;
        for (int i = 0; i < 8; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 8; i++) f[at + i] = v;
        for (int i = 0; i < 8; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce8(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 8; i++) sum += n[at + i];
        for (int i = 0; i < 8; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 8; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 8; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 8; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift8(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 8; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 8; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 8; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 8; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 8; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 8; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 8 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 8; i += 2) n[i] = i;
        for (int i = 8 - 1; i >= 0; i--) l[i] += i;
    }
    static int last8(int[] n, int at) {
        int i = at;
        for (; i < at + 8; i++) n[i] = 9;
        int j = 0;
        for (; j < 8; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill12(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 12; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 12; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 12; i++) n[at + i] = v + i;
        for (int i = 0; i < 12; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 12; i++) f[at + i] = v;
        for (int i = 0; i < 12; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce12(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 12; i++) sum += n[at + i];
        for (int i = 0; i < 12; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 12; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 12; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 12; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift12(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 12; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 12; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 12; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 12; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 12; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 12; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 12 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 12; i += 2) n[i] = i;
        for (int i = 12 - 1; i >= 0; i--) l[i] += i;
    }
    static int last12(int[] n, int at) {
        int i = at;
        for (; i < at + 12; i++) n[i] = 9;
        int j = 0;
        for (; j < 12; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill16(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 16; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 16; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 16; i++) n[at + i] = v + i;
        for (int i = 0; i < 16; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 16; i++) f[at + i] = v;
        for (int i = 0; i < 16; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce16(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 16; i++) sum += n[at + i];
        for (int i = 0; i < 16; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 16; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 16; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 16; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift16(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 16; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 16; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 16; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 16; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 16; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 16; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 16 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 16; i += 2) n[i] = i;
        for (int i = 16 - 1; i >= 0; i--) l[i] += i;
    }
    static int last16(int[] n, int at) {
        int i = at;
        for (; i < at + 16; i++) n[i] = 9;
        int j = 0;
        for (; j < 16; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill20(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 20; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 20; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 20; i++) n[at + i] = v + i;
        for (int i = 0; i < 20; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 20; i++) f[at + i] = v;
        for (int i = 0; i < 20; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce20(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 20; i++) sum += n[at + i];
        for (int i = 0; i < 20; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 20; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 20; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 20; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift20(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 20; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 20; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 20; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 20; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 20; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 20; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 20 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 20; i += 2) n[i] = i;
        for (int i = 20 - 1; i >= 0; i--) l[i] += i;
    }
    static int last20(int[] n, int at) {
        int i = at;
        for (; i < at + 20; i++) n[i] = 9;
        int j = 0;
        for (; j < 20; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill24(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 24; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 24; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 24; i++) n[at + i] = v + i;
        for (int i = 0; i < 24; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 24; i++) f[at + i] = v;
        for (int i = 0; i < 24; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce24(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 24; i++) sum += n[at + i];
        for (int i = 0; i < 24; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 24; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 24; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 24; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift24(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 24; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 24; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 24; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 24; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 24; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 24; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 24 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 24; i += 2) n[i] = i;
        for (int i = 24 - 1; i >= 0; i--) l[i] += i;
    }
    static int last24(int[] n, int at) {
        int i = at;
        for (; i < at + 24; i++) n[i] = 9;
        int j = 0;
        for (; j < 24; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill32(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 32; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 32; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 32; i++) n[at + i] = v + i;
        for (int i = 0; i < 32; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 32; i++) f[at + i] = v;
        for (int i = 0; i < 32; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce32(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 32; i++) sum += n[at + i];
        for (int i = 0; i < 32; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 32; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 32; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 32; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift32(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 32; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 32; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 32; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 32; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 32; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 32; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 32 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 32; i += 2) n[i] = i;
        for (int i = 32 - 1; i >= 0; i--) l[i] += i;
    }
    static int last32(int[] n, int at) {
        int i = at;
        for (; i < at + 32; i++) n[i] = 9;
        int j = 0;
        for (; j < 32; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill40(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 40; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 40; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 40; i++) n[at + i] = v + i;
        for (int i = 0; i < 40; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 40; i++) f[at + i] = v;
        for (int i = 0; i < 40; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce40(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 40; i++) sum += n[at + i];
        for (int i = 0; i < 40; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 40; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 40; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 40; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift40(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 40; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 40; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 40; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 40; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 40; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 40; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 40 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 40; i += 2) n[i] = i;
        for (int i = 40 - 1; i >= 0; i--) l[i] += i;
    }
    static int last40(int[] n, int at) {
        int i = at;
        for (; i < at + 40; i++) n[i] = 9;
        int j = 0;
        for (; j < 40; j++) n[j] += j;
        return i * 100 + j;
    }
    static void fill48(byte[] b, short[] s, int[] n, long[] l, float[] f, double[] d, int at, int v) {
        for (int i = 0; i < 48; i++) b[at + i] = (byte) v;
        for (int i = 0; i < 48; i++) s[at + i] = (short) (v + 1);
        for (int i = 0; i < 48; i++) n[at + i] = v + i;
        for (int i = 0; i < 48; i++) l[at + i] = v * 3L;
        for (int i = 0; i < 48; i++) f[at + i] = v;
        for (int i = 0; i < 48; i++) d[at + i] = f[at + i] * 0.5 + n[i];
    }
    static int reduce48(byte[] b, short[] s, int[] n, long[] l, int at) {
        int sum = 1, or = 0, max = -1000;
        long total = 5;
        for (int i = 0; i < 48; i++) sum += n[at + i];
        for (int i = 0; i < 48; i++) sum += b[at + i] & 0xff;
        for (int i = 0; i < 48; i++) or |= s[i] ^ n[at + i];
        for (int i = 0; i < 48; i++) max = Math.max(max, n[i]);
        for (int i = 0; i < 48; i++) total += l[at + i];
        return sum * 31 + or * 7 + max + (int) total;
    }
    static void shift48(byte[] b, int[] n, long[] l, int by) {
        for (int i = 0; i < 48; i++) n[i + 1] = n[i] + 1;
        for (int i = 0; i < 48; i++) n[i] = n[i + 1] * 3;
        for (int i = 0; i < 48; i++) n[i + 4] = n[i] - 2;
        for (int i = 0; i < 48; i++) n[i + 8] ^= n[i];
        for (int i = 0; i < 48; i++) n[i + by] = n[i] + 5;
        for (int i = 0; i < 48; i++) b[i + 5] = (byte) (b[i] + n[i]);
        for (int i = 2; i < 48 + 2; i++) l[i - 2] = l[i] + n[i];
        for (int i = 0; i < 2 * 48; i += 2) n[i] = i;
        for (int i = 48 - 1; i >= 0; i--) l[i] += i;
    }
    static int last48(int[] n, int at) {
        int i = at;
        for (; i < at + 48; i++) n[i] = 9;
        int j = 0;
        for (; j < 48; j++) n[j] += j;
        return i * 100 + j;
    }
    public static void main(String[] args) {
        long all = 0;
        for (int round = 0; round < 12000; round++) {
            byte[] b = new byte[128];
            short[] s = new short[128];
            int[] n = new int[128];
            long[] l = new long[128];
            float[] f = new float[128];
            double[] d = new double[128];
            int at = round % 13, by = round % 9;
            fill2(b, s, n, l, f, d, at, round); all = all * 31 + reduce2(b, s, n, l, at); shift2(b, n, l, by); all = all * 31 + last2(n, at) + reduce2(b, s, n, l, by);
            fill3(b, s, n, l, f, d, at, round); all = all * 31 + reduce3(b, s, n, l, at); shift3(b, n, l, by); all = all * 31 + last3(n, at) + reduce3(b, s, n, l, by);
            fill4(b, s, n, l, f, d, at, round); all = all * 31 + reduce4(b, s, n, l, at); shift4(b, n, l, by); all = all * 31 + last4(n, at) + reduce4(b, s, n, l, by);
            fill6(b, s, n, l, f, d, at, round); all = all * 31 + reduce6(b, s, n, l, at); shift6(b, n, l, by); all = all * 31 + last6(n, at) + reduce6(b, s, n, l, by);
            fill8(b, s, n, l, f, d, at, round); all = all * 31 + reduce8(b, s, n, l, at); shift8(b, n, l, by); all = all * 31 + last8(n, at) + reduce8(b, s, n, l, by);
            fill12(b, s, n, l, f, d, at, round); all = all * 31 + reduce12(b, s, n, l, at); shift12(b, n, l, by); all = all * 31 + last12(n, at) + reduce12(b, s, n, l, by);
            fill16(b, s, n, l, f, d, at, round); all = all * 31 + reduce16(b, s, n, l, at); shift16(b, n, l, by); all = all * 31 + last16(n, at) + reduce16(b, s, n, l, by);
            fill20(b, s, n, l, f, d, at, round); all = all * 31 + reduce20(b, s, n, l, at); shift20(b, n, l, by); all = all * 31 + last20(n, at) + reduce20(b, s, n, l, by);
            fill24(b, s, n, l, f, d, at, round); all = all * 31 + reduce24(b, s, n, l, at); shift24(b, n, l, by); all = all * 31 + last24(n, at) + reduce24(b, s, n, l, by);
            fill32(b, s, n, l, f, d, at, round); all = all * 31 + reduce32(b, s, n, l, at); shift32(b, n, l, by); all = all * 31 + last32(n, at) + reduce32(b, s, n, l, by);
            fill40(b, s, n, l, f, d, at, round); all = all * 31 + reduce40(b, s, n, l, at); shift40(b, n, l, by); all = all * 31 + last40(n, at) + reduce40(b, s, n, l, by);
            fill48(b, s, n, l, f, d, at, round); all = all * 31 + reduce48(b, s, n, l, at); shift48(b, n, l, by); all = all * 31 + last48(n, at) + reduce48(b, s, n, l, by);
            if (round % 100 == 0) all = all * 31 + java.util.Arrays.hashCode(b) + java.util.Arrays.hashCode(s) + java.util.Arrays.hashCode(n)
                + java.util.Arrays.hashCode(l) + java.util.Arrays.hashCode(f) + java.util.Arrays.hashCode(d);
            if (round % 2000 == 0) System.out.println(round + " " + all);
        }
        System.out.println(all);
    }
}
