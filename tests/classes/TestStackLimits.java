/** The stack ends in the interpreter, in compiled code and between: the same exception, and no lock stays. */
public class TestStackLimits {
    static int wide(int n) {
        long a = n, b = n + 1, c = n + 2, d = n + 3, e = n + 4, f = n + 5, g = n + 6, h = n + 7, i = n + 8, j = n + 9;
        int r = wide(n + 1);
        return (int) (r + a + b + c + d + e + f + g + h + i + j);
    }
    static int locked(Object lock) { synchronized (lock) { return locked(lock) + 1; } }
    synchronized int method() { return method() + 1; }
    static int mixed(Object a, TestStackLimits b, int n) {
        synchronized (a) { return n % 3 == 0 ? wide(n) : n % 3 == 1 ? mixed(a, b, n + 1) : b.other(a, n + 1); }
    }
    synchronized int other(Object a, int n) { synchronized (a) { return mixed(a, this, n * 3 + 1) + 1; } }
    static int called(int n) { return n == 0 ? 0 : 1 + called(n - 1); }

    static String round() {
        StringBuilder s = new StringBuilder();
        Object lock = new Object();
        TestStackLimits t = new TestStackLimits();
        for (int i = 0; i < 4; i++) {
            try {
                s.append(i == 0 ? wide(0) : i == 1 ? locked(lock) : i == 2 ? t.method() : mixed(lock, t, 1));
            } catch (StackOverflowError e) {
                s.append("overflow ").append(Thread.holdsLock(lock)).append(' ').append(Thread.holdsLock(t)).append(' ').append(called(100)).append('\n');
            }
        }
        return s.toString();
    }

    public static void main(String[] args) throws InterruptedException {
        for (int i = 0; i < 12; i++) {
            String[] result = new String[1];
            Thread thread = new Thread(() -> result[0] = round());
            thread.start();
            thread.join();
            if (!"overflow false false 100\n".repeat(4).equals(result[0])) throw new AssertionError("round " + i + ": " + result[0]);
        }
        System.out.println("done");
    }
}
