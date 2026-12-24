import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/** Objects that never leave a method, and what the interpreter gets of them when it has to go on. */
public class TestC2Escape {
    static class Point {
        int x, y;
        Point(int x, int y) { this.x = x; this.y = y; }
        Point plus(Point o) { return new Point(x + o.x, y + o.y); }
        int sum() { return x + y; }
        @Override public boolean equals(Object o) { return o instanceof Point p && p.x == x && p.y == y; }
        @Override public int hashCode() { return x * 31 + y; }
        @Override public String toString() { return "(" + x + " " + y + ")"; }
    }
    static class All {
        boolean z; byte b; char c; short s; int i; long l; float f; double d; Object o; Point p; All next;
        @Override public String toString() { return z + " " + b + " " + (int) c + " " + s + " " + i + " " + l + " " + f + " " + d + " " + o + " " + p + " " + (next == null ? "-" : next == this ? "self" : "[" + next + "]"); }
    }
    static class Late { int f(int x) { return x; } }
    static class Later extends Late { @Override int f(int x) { return -x; } }

    static Object kept;
    static int calls;

    static int plain(int n) { int s = 0; for (int i = 0; i < n; i++) { Point p = new Point(i, 3).plus(new Point(1, i)); s += p.sum() * p.x; } return s; }
    /** The same object over all iterations. */
    static int moves(int n) { Point p = new Point(0, 1); for (int i = 0; i < n; i++) { p.x += p.y; if ((i & 3) == 0) p.y ^= p.x; } return p.sum(); }
    static int narrow(int v) { All a = new All(); a.b = (byte) v; a.c = (char) v; a.s = (short) v; a.z = (v & 1) != 0; return a.b + a.c * 3 + a.s * 5 + (a.z ? 7 : 11); }
    static long array(int v) { long[] a = new long[4]; byte[] b = new byte[3]; a[1] = v; a[3] = a[1] * 2; b[2] = (byte) v; return a[0] + a[1] * 3 + a[3] + b[2] + a.length * 1000 + b.length; }
    static int filled(int v) { int[] a = new int[6]; for (int i = 0; i < a.length; i++) a[i] = v * i; int s = 0; for (int x : a) s = s * 3 + x; return s; }
    static boolean same(int v) { Point p = new Point(v, 1), q = new Point(v, 1); return p == q || p != p || !p.equals(q) || p == kept || q == null; }
    static int merged(boolean which, int v) { Point p = which ? new Point(v, 1) : new Point(2, v); return p.x * 10 + p.y; }

    /** One way is never taken until it is: the interpreter gets all of these. */
    static String rare(int v, Point given) {
        All a = new All();
        a.z = v > 0; a.b = (byte) v; a.c = (char) v; a.s = (short) v; a.i = v; a.l = v * 10000000000L; a.f = v / 3f; a.d = v / 7d;
        a.o = given; a.p = new Point(v, a.i + 1);
        a.next = new All(); a.next.p = a.p; a.next.i = 5;
        Object[] array = {a, given, null, a.p};
        char[] chars = {'a', (char) v};
        if (v == 1000) return a + " " + (array[0] == a) + (array[3] == a.next.p) + (array[1] == given) + array.length + (int) chars[1] + chars.length;
        return null;
    }
    static int inLoop(int n, int last) {
        Point p = new Point(1, 2);
        int s = 0;
        for (int i = 0; i < n; i++) {
            Point q = new Point(p.y, i);
            p.x += q.x; p.y = q.y;
            if (i == last) { kept = List.of(p, q); s += 1000000; }
            s += p.sum();
        }
        return s;
    }
    static int index(int[] a, int i) {
        Point p = new Point(i, 4);
        try { p.y = 5; p.x += a[i]; p.y = 6; } catch (ArrayIndexOutOfBoundsException e) { return p.sum() * 100 + 1; }
        return p.sum();
    }
    static int call(int v) { calls++; if (v < 0) throw new IllegalStateException("v" + v); return v + 1; }
    static int calling(int v) {
        Point p = new Point(v, 1);
        try { p.y = call(v); p.x++; p.y += call(v - 5); } catch (IllegalStateException e) { return p.x * 1000 + p.y; } finally { p.y++; calls += p.y; }
        return p.sum();
    }
    static int late(Late l, int v) { Point p = new Point(v, 2); int r = l.f(v); return r * 100 + p.sum(); }
    static int deep(int v, int limit) { Point p = new Point(v, limit); int below = v == 0 ? limit : deep(v - 1, limit); return below + p.x * p.y; }

    static int iterate(List<Integer> list) { int s = 0; for (Iterator<Integer> it = list.iterator(); it.hasNext();) s = s * 7 + it.next(); return s; }
    static long boxes(int n) { Long s = 0L; for (int i = 0; i < n; i++) s += i * 1000L; return s; }
    static int lambda(int n) { int[] sum = new int[1]; for (int i = 0; i < n; i++) { int k = i; Runnable r = () -> sum[0] += k; r.run(); } return sum[0]; }
    static String text(int v) { StringBuilder b = new StringBuilder(); b.append(v).append('-').append(v * 2); return b.toString(); }

    static String round(int k) {
        StringBuilder out = new StringBuilder();
        out.append(plain(20)).append(' ').append(moves(33)).append(' ').append(narrow(k * 77777)).append(' ').append(array(k)).append(' ').append(filled(k)).append(' ').append(same(k));
        out.append(' ').append(merged((k & 1) == 0, k)).append(' ').append(inLoop(20, -1)).append(' ').append(index(new int[] {7, 8}, k & 1)).append(' ').append(calling(k % 9 + 5));
        out.append(' ').append(deep(5, 3)).append(' ').append(iterate(List.of(1, 2, 3))).append(' ').append(boxes(10)).append(' ').append(lambda(9)).append(' ').append(text(k));
        rare(k % 1000, null);
        late(new Late(), k);
        return out.toString();
    }

    /** An argument is the number of rounds: a collection at each allocation takes its time. */
    public static void main(String[] args) {
        int hash = 0, rounds = args.length > 0 ? Integer.parseInt(args[0]) : 12000;
        for (int k = 0; k < rounds; k++) hash = hash * 31 + round(k).hashCode();
        System.out.println(hash + " " + calls + "\n" + round(12345));
        System.out.println(rare(1000, new Point(8, 9)));
        System.out.println(inLoop(20, 11) + " " + kept);
        System.out.println(index(new int[] {1, 2}, 2) + " " + index(new int[] {1, 2}, -1));
        System.out.println(calling(3) + " " + calling(-1) + " " + calls);
        System.out.println(late(new Later(), 6) + " " + late(new Late(), 6));
        // With memory to collect in between.
        List<String> all = new ArrayList<>();
        for (int k = 0; k < rounds / 4; k++) { if (k % (rounds / 120) == 0) all.add(rare(1000, new Point(k, 9))); round(k); }
        System.out.println(all.hashCode() + " " + all.get(all.size() - 1));
    }
}
