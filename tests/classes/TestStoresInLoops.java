/** Fields and elements that a loop stores to in each iteration: C2 may do it once behind the loop, if nothing sees the difference. */
public class TestStoresInLoops {
    int a, b, sum; long total; double real; Object ref; static int count; volatile int seen;
    int[] cell = new int[4];
    TestStoresInLoops other;

    void both(int n) { a = 0; b = 1; for (int i = 0; i < n; i++) { a = a + b; b = a - b; } }
    void sums(int[] x) { for (int i = 0; i < x.length; i++) { sum += x[i]; total += x[i]; real += x[i]; } }
    void constant(int n) { for (int i = 0; i < n; i++) sum = 7; }
    void element(int[] x, int n) { for (int i = 0; i < n; i++) x[1] = i * 3; }
    /** Both objects can be the same. */
    void twoObjects(TestStoresInLoops o, int n) { for (int i = 0; i < n; i++) { o.a = i; a = i * 2; } }
    int readsOther(TestStoresInLoops o, int n) { int s = 0; for (int i = 0; i < n; i++) { s += o.a; a = i; } return s; }
    /** The exception leaves the loop before the last store, or behind it. */
    void throwsBefore(int[] x, int n) { for (int i = 0; i < n; i++) { int v = x[i]; sum = v + i; } }
    void throwsBehind(int[] x, int n) { for (int i = 0; i < n; i++) { sum = i; total += x[i]; } }
    void conditional(int[] x) { for (int i = 0; i < x.length; i++) if (x[i] > 3) sum = i; }
    int leaves(int[] x, int what) { for (int i = 0; i < x.length; i++) { a = i; if (x[i] == what) return i; b = i; } return -1; }
    void nested(int n, int m) { for (int i = 0; i < n; i++) for (int j = 0; j < m; j++) { count++; sum = i * j; } }
    void nestedReads(int n, int m) { for (int i = 0; i < n; i++) { for (int j = 0; j < m; j++) a += j; b ^= a; } }
    void references(Object[] x) { for (int i = 0; i < x.length; i++) ref = x[i]; }
    void withVolatile(int n) { for (int i = 0; i < n; i++) { a = i; seen = i; b = a + seen; } }
    void twice(int n) { for (int i = 0; i < n; i++) { a = i; a = a + b; b = i; } }
    void longLoop(long n) { for (long i = 0; i < n; i++) { total += i; sum = (int) i; } }
    void calls(int n) { for (int i = 0; i < n; i++) { a = i; next(); } }
    void next() { b += a; }

    String state() { return a + " " + b + " " + sum + " " + total + " " + real + " " + ref + " " + count + " " + seen + " " + cell[1]; }

    static int run(boolean print) {
        TestStoresInLoops t = new TestStoresInLoops(), o = new TestStoresInLoops();
        StringBuilder s = new StringBuilder();
        for (int n : new int[] {0, 1, 2, 3, 7, 16, 33, 100}) {
            int[] x = new int[n]; Object[] r = new Object[n];
            for (int i = 0; i < n; i++) { x[i] = i * 5 % 11; r[i] = "r" + i; }
            t.both(n); s.append(t.state()).append('\n');
            t.sums(x); s.append(t.state()).append('\n');
            t.constant(n); t.element(t.cell, n); s.append(t.state()).append('\n');
            t.twoObjects(o, n); s.append(t.state()).append(o.a).append('\n');
            t.twoObjects(t, n); s.append(t.state()).append('\n');
            s.append(t.readsOther(o, n)).append(' ').append(t.readsOther(t, n)).append('\n');
            try { t.throwsBefore(x, n + 1); } catch (ArrayIndexOutOfBoundsException e) { s.append("thrown ").append(t.state()).append('\n'); }
            try { t.throwsBehind(x, n + 1); } catch (ArrayIndexOutOfBoundsException e) { s.append("thrown ").append(t.state()).append('\n'); }
            t.conditional(x); s.append(t.leaves(x, 9)).append(t.leaves(x, 50)).append(t.state()).append('\n');
            t.nested(n, 5); t.nested(5, n); s.append(t.state()).append('\n');
            t.nestedReads(n, 9); t.nestedReads(9, n); s.append(t.state()).append('\n');
            t.references(r); t.withVolatile(n); s.append(t.state()).append('\n');
            t.twice(n); t.longLoop(n); t.calls(n); s.append(t.state()).append('\n');
        }
        count = 0;
        if (print) System.out.print(s);
        return s.toString().hashCode();
    }

    public static void main(String[] args) throws Exception {
        int first = run(true), wrong = 0;
        for (int i = 0; i < 6000; i++) if (run(false) != first) wrong++;
        run(true);
        System.out.println("wrong " + wrong);
        TestStoresInLoops t = new TestStoresInLoops();
        System.gc();
        t.references(new Object[] {new int[3], new String("new")});
        System.gc();
        System.out.println(t.ref);
    }
}
