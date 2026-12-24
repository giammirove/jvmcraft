/** Collections, by other threads, while threads run compiled loops; and an endless compiled loop at exit. */
public class TestC1Safepoint {
    static long spin(long seed, int n) {
        long a = seed, b = seed ^ 0x55, c = 3, d = 4; double x = 1, y = seed;
        for (int i = 0; i < n; i++) { a = a * 6364136223846793005L + i; b ^= a >>> 13; c += b; d -= c; x = x * 0.999 + (i & 7); y += x; }
        return a ^ b ^ c ^ d ^ Double.doubleToLongBits(x + y);
    }
    static int forever(int i) { while (true) { i = i * 31 + 7; if (i == 0 && i == 1) return i; } }

    static class Node { Node next; int v; Node(Node n, int v) { next = n; this.v = v; } }

    public static void main(String[] args) throws Exception {
        long want = spin(5, 3_000_000);
        long[] got = new long[4];
        Object[] kept = new Object[4];
        Thread[] ts = new Thread[4];
        for (int t = 0; t < 4; t++) {
            int id = t;
            ts[t] = new Thread(() -> {
                String mine = "thread " + id;           // live across the compiled call
                for (int k = 0; k < 15; k++) got[id] += spin(5, 3_000_000);
                kept[id] = mine + " kept";
            });
            ts[t].start();
        }
        long sum = 0;
        for (int r = 0; r < 60; r++) {
            Node list = null;
            for (int i = 0; i < 20000; i++) list = new Node(list, i);
            for (Node n = list; n != null; n = n.next) sum += n.v;
            if (r % 10 == 0) System.gc();
        }
        for (Thread t : ts) t.join();
        for (int t = 0; t < 4; t++) System.out.println((got[t] == want * 15) + " " + kept[t]);
        System.out.println(sum);
        Thread d = new Thread(() -> forever(1));
        d.setDaemon(true);
        d.start();
        Thread.sleep(200);
        System.gc();
        System.out.println("done");
    }
}
