import java.util.function.IntBinaryOperator;
import java.util.function.Supplier;

/** Calls of all kinds, exceptions and locking. Prints the same on every VM. */
public class TestC1Calls {
    interface Shape { int area(int k); default int twice(int k) { return 2 * area(k); } static int unit() { return 1; } }
    interface Named { String name(); }
    static abstract class Base implements Shape, Named {
        int calls;
        public String name() { return getClass().getSimpleName(); }
        int hook(int x) { calls++; return x + 1; }
        private int secret(int x) { return x * 3; }
        int viaSecret(int x) { return secret(x); }
    }
    static class Square extends Base {
        final int side;
        Square(int side) { this.side = side; }
        public int area(int k) { return side * side + k; }
        int hook(int x) { return super.hook(x) * 2; }
    }
    static final class Rect extends Base {
        final int w, h;
        Rect(int w, int h) { this.w = w; this.h = h; }
        public int area(int k) { return w * h - k; }
        public int twice(int k) { return super.twice(k) + 1; }
    }
    static class Dot implements Shape, Named {
        public int area(int k) { return k & 7; }
        public int twice(int k) { return Shape.super.twice(k) - 1; }
        public String name() { return "dot"; }
    }

    static long many(int a, long b, float c, double d, int e, int f, int g, long h, Object i, int j, double k, float l,
                     double m, double n, double o, double p, double q, double r, float s) {
        return (long) (a + b * 3 + c * 5 + d * 7 + e * 11 + f * 13 + g * 17 + h * 19 + (i == null ? 0 : i.hashCode()) * 23L + j * 29
            + k * 31 + l * 37 + m * 41 + n * 43 + o * 47 + p * 53 + q * 59 + r * 61 + s * 67);
    }
    static long callMany(int x) {
        return many(x, x + 1L, x + 2f, x + 3d, x + 4, x + 5, x + 6, x + 7L, "k" + x, x + 8, x + 9d, x + 10f, x + 11d, x + 12d,
            x + 13d, x + 14d, x + 15d, x + 16d, x + 17f);
    }
    static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
    static float half(float x) { return x / 2; }
    static double third(double x) { return x / 3; }
    static double floats(float x) { return half(x) + third(x); }

    static int virtuals(Base b, int k) { return b.hook(k) + b.area(k) + b.viaSecret(k) + b.name().length(); }
    static int interfaces(Shape s, Named n, int k) { return s.area(k) + s.twice(k) + n.name().length() + Shape.unit() + s.toString().length() * 0; }

    static class Oops extends RuntimeException {
        final int code;
        Oops(int code) { super("oops " + code); this.code = code; }
    }
    static int thrower(int x) { if (x % 3 == 0) throw new Oops(x); if (x % 5 == 0) throw new IllegalStateException("five " + x); return x; }
    static String catches(int x) {
        int step = 1;
        long wide = x * 100L;
        double real = x / 2.0;
        try {
            step = 2;
            int y = thrower(x);
            step = 3;
            y += 60 / (x - 7);
            step = y;
            Object o = x == 8 ? null : "s" + x;
            step += o.hashCode() & 1;
            int[] a = new int[x % 11];
            a[4] = step;
            return "ok " + a[4] + " " + wide + " " + real;
        } catch (Oops e) {
            return "Oops " + e.code + " " + step + " " + wide + " " + real;
        } catch (ArithmeticException | NullPointerException e) {
            return e.getClass().getName() + " " + step + " " + wide + " " + real;
        } catch (RuntimeException e) {
            return e.getClass().getSimpleName() + " " + step + " " + wide + " " + real;
        } finally {
            fin += step;
        }
    }
    static int fin;
    static int loopCatch(int n) {
        int caught = 0, sum = 0;
        for (int i = 0; i < n; i++) {
            try { sum += thrower(i); } catch (Oops e) { caught++; sum -= e.code; continue; } catch (IllegalStateException e) { sum ^= caught; }
            finally { sum += 2; }
        }
        return sum * 31 + caught;
    }
    static int nested(int x) {
        try {
            try { return thrower(x); } catch (Oops e) { return thrower(x + 2) + 1000; }
        } catch (IllegalStateException e) { return -x; }
    }
    static int rethrow(int x) { try { return thrower(x); } catch (Oops e) { fin++; throw e; } }

    int count;
    static int total;
    synchronized int add(int x) { count += x; if (x < 0) throw new Oops(x); return count; }
    synchronized int addTwice(int x) { return add(x) + add(x); }
    static synchronized int addTotal(int x) { total += x; return total; }
    int block(Object lock, int x) {
        synchronized (lock) {
            synchronized (this) { count += x; if (x == 13) throw new Oops(13); }
            return count;
        }
    }
    static String held(TestC1Calls t, Object lock) { return Thread.holdsLock(t) + "/" + Thread.holdsLock(lock) + "/" + Thread.holdsLock(TestC1Calls.class); }

    static int depth;
    static void forever() { depth++; forever(); }
    static int foreverSync(TestC1Calls t) { synchronized (t) { return foreverSync(t) + 1; } }
    static String overflow() {
        TestC1Calls t = new TestC1Calls();
        try { forever(); return "no"; } catch (StackOverflowError e) {
            try { foreverSync(t); return "no"; } catch (StackOverflowError f) { return "overflow " + (depth > 500) + " " + Thread.holdsLock(t); }
        }
    }

    static String lambdas(int x) {
        IntBinaryOperator op = (a, b) -> a * b + x;
        Supplier<String> s = () -> "x=" + x;
        return op.applyAsInt(x, 3) + s.get();
    }
    static int grid(int a, int b) {
        int sum = 0;
        int[][] g = new int[a][b];
        long[][][] h = new long[a][2][];
        for (int i = 0; i < a; i++) for (int j = 0; j < b; j++) { g[i][j] = i * j; sum += g[i][j]; }
        return sum + h.length + h[a - 1].length + (h[0][1] == null ? 5 : 0);
    }
    static int natives(Object o, int[] a) {
        int[] c = a.clone();
        System.arraycopy(a, 0, c, 1, a.length - 1);
        return c[c.length - 1] + (o.getClass() == String.class ? 1 : 2) + (int) (Math.floor(Math.sqrt(a.length)));
    }
    static String line(int x) { StackTraceElement e = new Throwable().getStackTrace()[0]; return e.getMethodName() + x; }
    static String trace(int x) {
        try { rethrow(x); return "none"; } catch (RuntimeException e) {
            StringBuilder b = new StringBuilder();
            for (StackTraceElement f : e.getStackTrace()) {
                b.append(f.getMethodName()).append(':').append(f.getLineNumber()).append(' ');
                if (f.getMethodName().equals("round")) break;
            }
            return b.toString();
        }
    }

    static void contend() throws InterruptedException {
        TestC1Calls t = new TestC1Calls();
        Object lock = new Object();
        Thread[] all = new Thread[4];
        for (int i = 0; i < all.length; i++) {
            all[i] = new Thread(() -> { for (int k = 0; k < 20000; k++) { t.add(1); t.block(lock, 1); } });
            all[i].start();
        }
        for (Thread x : all) x.join();
        System.out.println("contend " + t.count);
    }

    static String round(int i) {
        Base b = i % 2 == 0 ? new Square(i) : new Rect(i, i + 1);
        TestC1Calls t = new TestC1Calls();
        Object lock = new Object();
        StringBuilder s = new StringBuilder();
        s.append(callMany(i)).append(' ').append(fib(i % 12)).append(' ').append(floats(i)).append(' ');
        s.append(virtuals(b, i)).append(' ').append(interfaces(b, b, i)).append(' ').append(interfaces(new Dot(), new Dot(), i)).append('\n');
        s.append(catches(i)).append(' ').append(fin).append(' ').append(loopCatch(i)).append(' ').append(nested(i)).append('\n');
        String r;
        try { r = "" + t.addTwice(i % 4 == 0 ? -i : i); } catch (Oops e) { r = e.getMessage(); }
        s.append(r).append(' ').append(addTotal(i)).append(' ');
        try { r = "" + t.block(lock, i); } catch (Oops e) { r = e.getMessage(); }
        s.append(r).append(' ').append(held(t, lock)).append(' ');
        try { r = "" + t.block(null, i); } catch (NullPointerException e) { r = "npe"; }
        s.append(r).append('\n');
        s.append(lambdas(i)).append(' ').append(grid(i % 5 + 1, i % 7)).append(' ').append(natives(i % 2 == 0 ? "" : t, new int[] {i, 2, 3, i}));
        s.append(' ').append(line(i)).append(' ').append(trace(i));
        try { r = "" + virtuals(null, i); } catch (NullPointerException e) { r = "npe"; }
        s.append(r).append(' ');
        try { grid(-1, i); } catch (NegativeArraySizeException e) { r = "size " + e.getMessage(); }
        s.append(r);
        char[] wide = {(char) (0x4e00 + i)};
        return i + " " + s + " " + new String(wide).hashCode();
    }
    /** Of the values of so many rounds. */
    public static int digest(int rounds) {
        total = fin = 0;
        int h = 0;
        for (int i = 0; i < rounds; i++) h = 31 * h + round(i % 40).hashCode();
        return 31 * h + overflow().hashCode();
    }

    public static void main(String[] args) throws InterruptedException {
        int rounds = args.length > 0 ? Integer.parseInt(args[0]) : 3000;
        for (int i = 0; i < rounds; i++) {
            String s = round(i % 40);
            if (i >= rounds - 40) System.out.println(s);
        }
        System.out.println(digest(400) + " " + digest(40));
        System.out.println(overflow() + " " + overflow());
        contend();
    }
}
