/** Threads whose only references are in their frames, while another thread runs
 *  collections back to back: a thread still waking from one collection must have
 *  its frames scanned by the next. test() returns the number of bad objects. */
public class TestBackToBackGc {
    static final class Node { final int id; final Node next; Node(int id, Node next) { this.id = id; this.next = next; } }
    static volatile boolean stop;
    static final java.util.concurrent.atomic.AtomicInteger bad = new java.util.concurrent.atomic.AtomicInteger();

    static void work(int seed) {
        int n = seed;
        while (!stop) {
            Node a = new Node(n, null);
            int[] b = {n, n + 1, n + 2};
            Node c = new Node(n + 3, a);
            int spin = 0;
            for (int i = 0; i < 2000; i++) spin += i & n;
            if (a.id != n || b.length != 3 || b[2] != n + 2 || c.id != n + 3 || c.next != a) bad.incrementAndGet();
            n += 7 + (spin & 1);
        }
    }
    public static int test() throws Exception {
        Thread[] ts = new Thread[32];
        for (int i = 0; i < ts.length; i++) { int s = i * 1000; ts[i] = new Thread(() -> work(s)); ts[i].start(); }
        for (int i = 0; i < 400; i++) System.gc();
        stop = true;
        for (Thread t : ts) t.join();
        return bad.get();
    }
    public static void main(String[] a) throws Exception { System.out.println("bad=" + test()); }
}
