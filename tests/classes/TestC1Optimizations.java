import java.util.Arrays;

/** Value numbering, code moved out of loops, null and range checks that can't fail, and conditional expressions. */
public class TestC1Optimizations {
    static class Box {
        int i; long j; byte b; char c; short s; boolean z; float f; double d; Box next; Object o; volatile int v; int[] a;
        Box() { }
        Box(int i) { this.i = i; this.b = (byte) i; this.c = (char) i; this.s = (short) i; this.z = i % 3 == 0; }
    }
    static int st;
    static int[] shared = new int[16];
    static Box box = new Box(5);

    // Loads that are the same, unless something was stored in between.
    static int sameLoads(Box x, Box y) { int r = x.i + x.i * 31; y.i = r; return r * 7 + x.i; }
    static int otherField(Box x, Box y) { int r = x.i; y.s = 3; y.j = 4; return r * 31 + x.i; }
    static int elements(int[] x, int[] y, byte[] z, int i) { int r = x[i] + x[i]; y[i] = r + 1; z[i] = 9; return r * 31 + x[i]; }
    static int calls(Box x) { int r = x.i; change(x); return r * 31 + x.i; }
    static void change(Box x) { for (int k = 0; k < 3; k++) x.i += k; if (x.i > 1000000) x.i = 0; }
    static int statics() { int r = st; st = r + 1; return r * 31 + st + st; }
    static int branches(Box x, Box y, int n) { int r = x.i; if (n % 3 == 0) y.i = n; else if (n % 3 == 1) y.next = x; return r * 31 + x.i; }
    static int volatiles(Box x, Box y) { int r = x.i + x.v; y.v = r; return r * 31 + x.v + x.i; }

    // Loads of what was just stored, as narrow as the field.
    static int narrow(Box x, int v) {
        x.b = (byte) v; x.i = v; x.c = (char) (v * 3); x.s = (short) (v * 5); x.z = (v & 4) != 0; x.f = v; x.d = v * 0.5; x.j = (long) v << 20;
        return ((x.b * 31 + x.c) * 31 + x.s) * 31 + (x.z ? 1 : 0) + x.i + (int) x.f + (int) x.d + (int) (x.j >> 7);
    }
    static int fresh(int v) {
        Box x = new Box(v), y = new Box();
        y.i = 0; y.next = x; x.i = v + 1; Box z = y.next; z.i++; y.o = y; ((Box) y.o).i = 8;
        return ((x.i * 31 + y.i) * 31 + x.b + x.c + x.s) * 31 + (x.z ? 1 : 0) + (y.next == x ? 2 : 3) + (y.a == null ? 5 : 6);
    }
    static int cast(Object o, int v) { Box x = new Box(v); Box y = (Box) (Object) x; y.i = 77; Box q = v % 2 == 0 ? x : box; q.i = v; return x.i * 31 + y.i + (o instanceof Box w ? w.i : 0); }

    // What doesn't change in a loop is computed before it, but what goes wrong there has to happen where it did.
    static int invariant(int[] a, Box x, int n) { int r = 0; for (int i = 0; i < n; i++) r += a.length * x.i + (n ^ 77) + a[3]; return r; }
    static int storesInLoop(int[] a, Box x, Box y, int n) { int r = 0; for (int i = 0; i < n; i++) { r = r * 3 + x.i + a[3]; y.i = r; a[i & 3] = i; } return r; }
    static int nullInLoop(int[] a, Box x, int n) { int r = 0; for (int i = 0; i < n; i++) { r++; st += r; if (i == 5) r += x.i; if (i == 7) r += a.length; } return r; }
    static int neverRuns(int[] a, Box x, int n) { int r = 1; for (int i = 0; i < n; i++) r += a[100] + x.i; return r; }
    static int conditional(int[] a, int k, int n) { int r = 0; for (int i = 0; i < n; i++) if (i == n - 1 && k < a.length) r += a[k]; return r; }
    static int catching(int[] a, Box x, int n) {
        int i = 0, r = 0;
        try { for (; i < n; i++) { r += i; st++; r += x.i + a[i]; } } catch (NullPointerException e) { return -r - i; } catch (ArrayIndexOutOfBoundsException e) { return r * 31 + i; }
        return r;
    }
    static int nested(int[][] m, int n) { int r = 0; for (int i = 0; i < n; i++) for (int j = 0; j < n; j++) r = r * 3 + m[i][j] * m[j][i]; return r; }
    static int division(int n, int d) { int r = 0; for (int i = 0; i < n; i++) if (d != 0) r += 1000 / d; return r; }

    // Range checks.
    static int sum(int[] a) { int r = 0; for (int i = 0; i < a.length; i++) r += a[i]; return r; }
    static int down(int[] a) { int r = 0; for (int i = a.length - 1; i >= 0; i--) r = r * 3 + a[i]; return r; }
    static int from(int[] a, int s, int n) { int r = 0; for (int i = s; i < n; i++) r = r * 3 + a[i]; return r; }
    static int pairs(int[] a) { int r = 0; for (int i = 0; i < a.length - 1; i++) for (int j = i + 1; j < a.length; j++) if (a[i] > a[j]) r++; return r; }
    static int window(int[] a, int i) { a[i] = 1; a[i + 2] = 2; a[i + 1] = 3; a[i - 1] = 4; return a[i] + a[i + 1] * 3 + a[i - 1] * 7; }
    static int constants(int[] a) { int r = a[2]; r += a[5] * 3; st++; r += a[0] * 5; r += a[4] * 7; return r; }
    static int modulo(int[] a, int i) { return i >= 0 ? a[i % a.length] : a[(i & 7) % a.length]; }
    static int masked(int[] a, int i) { return a.length >= 8 ? a[i & 7] : -1; }
    static int farAway(int[] a, int i, int n) { if (i >= 0 && i < n) { if (i + 5 < a.length) return a[i + 5]; } return -1; }
    static int difference(int[] a, int i, int k) { if (i >= k) { int x = i - k; if (x < a.length) return a[x]; } return -1; }
    static int sumBelow(int[] a, int z, int k) { if (z < k + 1000) if (z >= 0) if (k + 1000 <= a.length) return a[z]; return -1; }
    static int wraps(int[] a, int i) { int r = 0; for (int k = 0; k < 6; k++) { if (i < a.length) r = r * 3 + a[i]; i++; } return r; }
    static int wrapsInLoop(int[] a, int start) { int i = 0, r = 0; do { if (i < a.length && i != 3) r += a[i]; i += start; } while (i != 0 && r < 100000); return r; }
    static int earlier(int[] a, int[] b, int n) { int p = 0, r = 0; for (int k = 0; k < n; k++) { int v = b[k]; if (v >= 0 && v < a.length) r = r * 3 + a[p]; p = v; } return r; }
    static int swapped(int[] a, int n) { int p = 0, q = 1, r = 0; while (n-- > 0) { r = r * 3 + a[p]; int t = p; p = q; q = t + 2; } return r; }
    static int copy(int[] from, int[] to) { int n = Math.min(from.length, to.length); for (int i = 0; i < n; i++) to[i] = from[i]; return n; }
    static int fixed() { int[] a = new int[10]; for (int i = 0; i < 10; i++) a[i] = i * i; int r = 0; for (int i = 9; i >= 0; i -= 3) r = r * 5 + a[i]; return r; }
    static int notEqual(int[] a, int n) { int r = 0; for (int i = 0; i != n; i++) r = r * 3 + a[i]; return r; }

    // Conditional expressions, and tests of them.
    static boolean less(int x, int y) { return x < y; }
    static boolean same(Object x, Object y) { return x == y; }
    static int choose(int x, int y, Box p, Box q) {
        int r = x < y ? x : y; r = r * 31 + (x > 0 ? 1 : 0); r = r * 31 + (less(x, y) ? 3 : 4) + (!less(y, x) ? 5 : 6) + (same(p, q) || less(x, 3) ? 7 : 8);
        long l = x == y ? x : 5000000000L; Box b = p != null ? p : q; Object o = less(x, y) ? p : "text";
        return r * 31 + (int) (l >> 3) + (b == null ? 1 : b.i) + (o == null ? 2 : 3) + (less(x, y) == less(y, x) ? 10 : 20);
    }

    static int attempt(int which, int i) {
        int[] small = {5, 1, 4, 2, 3}, a = new int[12];
        for (int k = 0; k < a.length; k++) a[k] = k * 3 + i % 5;
        Box x = new Box(i), y = i % 4 == 0 ? x : new Box(i + 1), none = i % 50 == 49 ? null : x;
        int[] missing = i % 60 == 59 ? null : a;
        switch (which) {
            case 0: return sameLoads(x, y) + otherField(x, y) * 3 + branches(x, y, i) * 5 + volatiles(x, y) * 7;
            case 1: return elements(a, i % 2 == 0 ? a : small.clone(), new byte[8], i % 5) + calls(x) * 3 + statics();
            case 2: return narrow(x, i * 7919) + fresh(i * 31) * 3 + cast(y, i) * 5 + box.i;
            case 3: return invariant(missing, none, i % 20) + storesInLoop(a, x, y, i % 9 + 1);
            case 4: return nullInLoop(missing, none, i % 12);
            case 5: return neverRuns(small, x, i % 30 == 29 ? 1 : 0) + conditional(small, i % 11, i % 7);
            case 6: return catching(missing, none, i % 16) + division(i % 9, i % 4);
            case 7: return nested(new int[][] {small, small, a, small}, i % 40 == 39 ? 5 : 4) + sum(a) + down(a);
            case 8: return from(a, i % 13 - 1, i % 14);
            case 9: return pairs(a) + pairs(small) * 3 + copy(a, small) + fixed() + notEqual(small, i % 5);
            case 10: return window(a, i % 14);
            case 11: return constants(i % 25 == 24 ? new int[i % 7] : a) + modulo(a, i - 50) + masked(small, i) + masked(a, i);
            case 12: return farAway(a, i % 3 == 0 ? i % 12 : Integer.MAX_VALUE - i % 8, Integer.MAX_VALUE);
            case 13: return difference(a, i % 2 == 0 ? Integer.MAX_VALUE - i % 3 : i % 12, i % 2 == 0 ? -5 : i % 7);
            case 14: return sumBelow(a, i % 20, i % 2 == 0 ? Integer.MAX_VALUE - 5 : -990 - i % 5);
            case 15: return wraps(a, i % 3 == 0 ? Integer.MAX_VALUE - i % 5 : i % 11);
            case 16: return wrapsInLoop(a, 1 << 30 - i % 3);
            case 17: return earlier(a, new int[] {i % 12, i % 30, -1, 3, 12, 2, i % 5}, i % 8);
            case 18: return swapped(a, i % 11);
            default: return choose(i % 7, i % 5, none, i % 3 == 0 ? none : y);
        }
    }

    static long round(int which, int n, StringBuilder log) {
        long h = 0;
        for (int i = 0; i < n; i++) {
            int r;
            try { r = attempt(which, i); } catch (NullPointerException | ArrayIndexOutOfBoundsException e) { r = e.getMessage() != null && e instanceof ArrayIndexOutOfBoundsException ? e.getMessage().hashCode() : 1; if (i < 60) log.append(which).append(' ').append(i).append(' ').append(e.getClass().getSimpleName()).append('\n'); }
            h = h * 31 + r;
        }
        return h * 31 + st;
    }

    static long digest(int n) {
        long h = 0;
        for (int which = 0; which < 20; which++) h = h * 31 + round(which, n, new StringBuilder());
        return h;
    }

    public static void main(String[] args) {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        for (int which = 0; which < 20; which++) {
            StringBuilder log = new StringBuilder();
            long h = round(which, n, log);
            System.out.println(which + ": " + h);
            System.out.print(log);
        }
        System.out.println(Arrays.hashCode(shared) + " " + digest(1000));
    }
}
