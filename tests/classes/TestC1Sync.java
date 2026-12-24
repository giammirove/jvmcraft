/**
 * Synchronized methods that are inlined: their locks are released however they are left,
 * and held until then. Prints the same with every JVM.
 */
public class TestC1Sync {
    static class Failure extends RuntimeException { Failure(String s) { super(s); } }

    static class Account {
        final Account next;
        int value;
        Account(Account next) { this.next = next; }

        synchronized int add(int x) { value += x; return value; }
        synchronized int checked(int x) { if (x % 5 == 0) throw new Failure("five"); return x; }
        synchronized int both(int x) { return next.add(x) + next.checked(x); }
        synchronized int again(int x) { return add(x) + checked(x + 1); }
        synchronized int handles(int x) {
            try { return next.checked(x); } catch (Failure e) { return holds(this) + 2 * holds(next); }
        }
        synchronized int divide(int x) { return 100 / x; }
        synchronized int loop(int n) { int s = 0; for (int i = 0; i < n; i++) s += value ^ i; return s; }
        synchronized int element(int[] a, int i) { return a[i]; }
        synchronized void nothing() { }
    }

    static int total;
    static synchronized int count(int x) { return total += x; }
    static synchronized int countChecked(int x) { if (x % 7 == 0) throw new Failure("seven"); return count(x); }

    static int holds(Object o) { return Thread.holdsLock(o) ? 1 : 0; }
    /** 0 if nothing is left locked. */
    static int held(Account a, Account b) { return holds(a) + 2 * holds(b) + 4 * holds(TestC1Sync.class); }

    static int step(Account a, Account b, int i) {
        int r = 0;
        try { r += a.both(i); } catch (Failure e) { r += 1 + 10 * held(a, b); }
        try { r += a.again(i); } catch (Failure e) { r += 2 + 10 * held(a, b); }
        try { r += a.divide(i % 4); } catch (ArithmeticException e) { r += 3 + 10 * held(a, b); }
        try { r += a.element(new int[3], i % 4); } catch (ArrayIndexOutOfBoundsException e) { r += 4 + 10 * held(a, b); }
        try { r += countChecked(i); } catch (Failure e) { r += 5 + 10 * held(a, b); }
        try { Account none = i % 11 == 0 ? null : a; r += none.add(1); } catch (NullPointerException e) { r += 6 + 10 * held(a, b); }
        r += a.handles(i) + a.loop(i % 6);
        a.nothing();
        // One lock inside the other, and one that is held already.
        synchronized (b) { r += b.add(i) + 100 * held(a, b); }
        return r + 1000 * held(a, b);
    }

    static long digest(int n) {
        Account b = new Account(null), a = new Account(b);
        total = 0;
        long sum = 0;
        for (int i = 0; i < n; i++) sum = sum * 31 + step(a, b, i);
        return sum;
    }

    /** Who catches it, and what the trace says. */
    static String trace() {
        Account b = new Account(null), a = new Account(b);
        try { return "" + a.both(5); } catch (Failure e) {
            StringBuilder s = new StringBuilder(e.getMessage());
            for (StackTraceElement t : e.getStackTrace()) {
                s.append(' ').append(t.getMethodName()).append(':').append(t.getLineNumber());
                if (t.getMethodName().equals("trace")) break;
            }
            return s.toString();
        }
    }

    static class Slot {
        int value;
        boolean full;
        synchronized void put(int x) throws InterruptedException { while (full) wait(); value = x; full = true; notifyAll(); }
        synchronized int take() throws InterruptedException { while (!full) wait(); full = false; notifyAll(); return value; }
    }

    static long threads(int n) throws InterruptedException {
        Account shared = new Account(null), outer = new Account(shared);
        Slot slot = new Slot();
        total = 0;
        long[] sum = new long[1];
        Thread[] all = new Thread[4];
        for (int t = 0; t < 4; t++) {
            all[t] = new Thread(() -> {
                for (int i = 0; i < n; i++) {
                    count(1);
                    try { outer.both(i % 10); } catch (Failure e) { shared.add(1); }
                }
            });
        }
        Thread producer = new Thread(() -> { try { for (int i = 0; i < n / 10; i++) slot.put(i); } catch (InterruptedException e) { } });
        Thread consumer = new Thread(() -> { try { for (int i = 0; i < n / 10; i++) sum[0] += slot.take(); } catch (InterruptedException e) { } });
        for (Thread t : all) t.start();
        producer.start(); consumer.start();
        for (Thread t : all) t.join();
        producer.join(); consumer.join();
        return total * 1_000_000_000L + shared.value * 1000L + sum[0];
    }

    public static void main(String[] args) throws InterruptedException {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        System.out.println(digest(n));
        System.out.println(trace());
        System.out.println(threads(n));
    }
}
