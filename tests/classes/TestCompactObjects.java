import java.util.Arrays;

/** Objects of all sizes keep their fields, and short arrays compare by their elements only. */
public class TestCompactObjects {
    static class Empty {}
    static class OneByte { byte a; }
    static class OneInt { int a; }
    static class TwoInts { int a, b; }
    static class ThreeInts extends TwoInts { int c; }
    static class OneLong { long a; }
    static class Mixed extends OneInt { long b; Object c; byte d; }
    static class Large extends Mixed { long e, f, g, h, i, j, k, l; Object m; }
    static class Clones implements Cloneable {
        int a; long b; Object c;
        Clones copy() throws CloneNotSupportedException { return (Clones) clone(); }
    }

    /** New objects are where this was, once it is collected: it must not show. */
    static void fillMemory(int seed) {
        long random = seed;
        for (int i = 0; i < 4000; i++) {
            long[] garbage = new long[64];
            for (int k = 0; k < garbage.length; k++) { random = random * 6364136223846793005L + 1442695040888963407L; garbage[k] = random; }
            sink = garbage;
        }
        System.gc();
    }
    static Object sink;

    static long create(int n) {
        long sum = 0;
        Object[] kept = new Object[64];
        for (int i = 0; i < n; i++) {
            TwoInts two = new TwoInts(); ThreeInts three = new ThreeInts(); OneLong one = new OneLong(); Mixed mixed = new Mixed(); Large large = new Large();
            sum += two.a + two.b + three.a + three.b + three.c + one.a + mixed.a + mixed.b + mixed.d + large.a + large.b + large.e + large.l;
            if (mixed.c != null || large.c != null || large.m != null) sum += 1L << 40;
            two.b = i; three.c = i; one.a = i; mixed.b = i; mixed.c = two; large.l = i; large.m = mixed;
            kept[i & 63] = new Empty(); kept[i * 7 & 63] = three; kept[i * 5 & 63] = large; kept[i * 3 & 63] = one;
            Object o = kept[i * 11 & 63];
            if (o instanceof Large l) sum += l.l + ((TwoInts) ((Mixed) l.m).c).b;
            else if (o instanceof ThreeInts t) sum += t.c;
            else if (o instanceof OneLong l) sum += l.a;
            else if (o instanceof Empty) sum++;
        }
        return sum;
    }

    static int compare(byte[] bytes, String text) {
        int equal = 0;
        for (int from = 0; from < 40; from++) {
            for (int length = 0; length <= 35; length++) {
                byte[] a = Arrays.copyOfRange(bytes, from, from + length), b = Arrays.copyOfRange(bytes, from, from + length);
                if (Arrays.equals(a, b)) equal++;
                if (text.substring(from, from + length).equals(new String(b, java.nio.charset.StandardCharsets.ISO_8859_1))) equal++;
                if (length > 0) { b[length - 1]++; if (Arrays.equals(a, b)) equal += 1000000; }
                char[] c = new char[length], d = new char[length];
                if (Arrays.equals(c, d)) equal++;
            }
        }
        return equal;
    }

    public static void main(String[] args) throws Exception {
        byte[] bytes = new byte[100];
        for (int i = 0; i < bytes.length; i++) bytes[i] = (byte) (33 + i % 90);
        String text = new String(bytes, java.nio.charset.StandardCharsets.ISO_8859_1);
        long sum = 0;
        for (int i = 0; i < 40; i++) { fillMemory(i); sum = sum * 31 + create(3000); sum = sum * 31 + compare(bytes, text); }
        System.out.println(sum);

        Clones c = new Clones();
        c.a = 5; c.b = 1L << 40; c.c = "text";
        for (int i = 0; i < 30000; i++) { Clones d = c.copy(); if (d == c || d.a != 5 || d.b != 1L << 40 || d.c != c.c) throw new AssertionError(); c = d; }
        Object[] locks = new Object[1000];
        int[] hashes = new int[locks.length];
        for (int i = 0; i < locks.length; i++) { locks[i] = i % 2 == 0 ? new Empty() : new OneByte(); hashes[i] = System.identityHashCode(locks[i]); }
        fillMemory(1);
        for (int i = 0; i < locks.length; i++) {
            synchronized (locks[i]) { if (System.identityHashCode(locks[i]) != hashes[i] || !Thread.holdsLock(locks[i])) throw new AssertionError(); }
        }
        System.out.println("done");
    }
}
