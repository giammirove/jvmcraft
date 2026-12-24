import java.util.function.IntBinaryOperator;

/**
 * Small methods that C1 puts in their callers: exceptions that go to handlers of any of
 * them, stack traces, null receivers, loops, recursion, locks, and classes that are first
 * used deep in there. Prints the same with every JVM.
 */
public class TestC1Inlining {
    int value;
    TestC1Inlining next;
    TestC1Inlining(int value, TestC1Inlining next) { this.value = value; this.next = next; }
    int get() { return value; }
    int nextValue() { return next.get(); }
    void set(int v) { value = v; }

    static int add(int a, int b) { return a + b; }
    static long wide(long a, int b, double c) { return a * b + (long) c; }
    static byte narrow(int x) { return (byte) x; }
    static boolean odd(int x) { return (x & 1) != 0; }
    static int pick(boolean b, int x, int y) { return b ? x : y; }
    static int sumTo(int n) { int s = 0; for (int i = 0; i < n; i++) s = add(s, i); return s; }

    static int values(int n) {
        TestC1Inlining o = new TestC1Inlining(1, new TestC1Inlining(2, null));
        long sum = 0;
        for (int i = 0; i < n; i++) {
            o.set(add(o.get(), i));
            sum += wide(i, o.nextValue(), i * 0.5) + narrow(i) + pick(odd(i), o.get() & 7, sumTo(i & 7));
        }
        return (int) (sum ^ sum >>> 32);
    }

    static int divide(int a, int b) { return a / b; }
    static int element(int[] a, int i) { return a[i]; }
    static int fail(int i) { throw new IllegalStateException("fail " + i); }
    static int check(int i) { if (i % 11 == 0) return fail(i); return i; }
    static int caught(int a, int b) { try { return divide(a, b); } catch (ArithmeticException e) { return -1; } }
    static int cleanedUp(int[] a, int i) {
        int n = 1;
        try { n += element(a, i); n += 5; } finally { n *= 2; a[0] = n; }
        return n;
    }

    static int handlers(int n) {
        int[] a = {1, 2, 3, 4};
        int sum = 0;
        for (int i = 0; i < n; i++) {
            int seen = i;
            try {
                seen += caught(i, i % 3);
                sum += cleanedUp(a, i % 5);
                seen *= 3;
                sum += check(i);
                seen++;
            } catch (ArrayIndexOutOfBoundsException e) {
                sum += seen + e.getMessage().length();
            } catch (IllegalStateException e) {
                sum += seen ^ e.getMessage().length();
            } finally {
                sum += 7;
            }
        }
        return sum;
    }

    static int receivers(int n) {
        TestC1Inlining o = new TestC1Inlining(1, null);
        int sum = 0;
        for (int i = 0; i < n; i++) {
            TestC1Inlining x = i % 50 == 0 ? null : o;
            try { sum += x.get(); sum += o.nextValue(); } catch (NullPointerException e) { sum += e.getStackTrace().length > 0 ? 3 : 0; }
        }
        return sum;
    }

    static int inner(int[] a, int i) { return element(a, i) + 1; }
    static int middle(int[] a, int i) { return inner(a, i) + 1; }
    static String trace(int n) {
        String last = "";
        int[] a = new int[3];
        for (int i = 0; i < n; i++) {
            try { middle(a, i % 4); }
            catch (ArrayIndexOutOfBoundsException e) {
                StringBuilder b = new StringBuilder();
                for (StackTraceElement t : e.getStackTrace()) {
                    b.append(t.getMethodName()).append(':').append(t.getLineNumber()).append(' ');
                    if (t.getMethodName().equals("trace")) break;
                }
                last = b.toString();
            }
        }
        return last;
    }

    static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
    static boolean even(int n) { return n == 0 || !even(n - 1); }

    static synchronized int locked(int x) { return x + 1; }
    static int locks(int n) {
        Object lock = new Object();
        int sum = 0;
        for (int i = 0; i < n; i++) {
            try { synchronized (lock) { sum += locked(check(i)); } }
            catch (IllegalStateException e) { sum += Thread.holdsLock(lock) ? 1000 : 1; }
        }
        return sum;
    }

    /** First used in methods that are inlined, and when the caller has values on its stack. */
    static class First { static int count = 40; static int up(int by) { return count += by; } }
    static class Second { final int x; Second(int x) { this.x = x; } int x() { return x; } }
    static int rare(int i, int at) { if (i >= at) return First.up(i & 1) + new Second(i).x(); return i; }
    static int through(int i, int at) { return 3 * rare(i, at) + (i << 1); }
    static int late(int n) {
        long base = 5;
        int sum = 0;
        for (int i = 0; i < n; i++) sum += (int) (base * i) + through(i, n - 100) - (int) base;
        // As at first, for the next time.
        First.count = 40;
        return sum;
    }

    static String text(int i) { return "v" + i; }
    static int objects(int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) sum += text(i).length() + new Second(i).x() + new int[] {i, 2}[i & 1];
        return sum;
    }

    static int lambdas(int n) {
        IntBinaryOperator f = (a, b) -> add(a, b) * 3;
        int sum = 0;
        for (int i = 0; i < n; i++) sum = f.applyAsInt(sum, i);
        return sum;
    }

    static int digest(int n) {
        int all = values(n);
        all = all * 31 + handlers(n);
        all = all * 31 + receivers(n);
        all = all * 31 + trace(n).length();
        all = all * 31 + fib(18) + (even(n % 500) ? 1 : 0);
        all = all * 31 + locks(n);
        all = all * 31 + late(n);
        all = all * 31 + objects(n);
        return all * 31 + lambdas(n);
    }

    public static void main(String[] args) {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20_000;
        for (int round = 0; round < 3; round++) {
            System.out.println("values " + values(n) + " handlers " + handlers(n) + " receivers " + receivers(n));
            System.out.println(trace(n));
            System.out.println("fib " + fib(20) + " " + even(501) + " locks " + locks(n) + " late " + late(n));
            System.out.println("objects " + objects(n) + " lambdas " + lambdas(n));
        }
        System.out.println(digest(n));
    }
}
