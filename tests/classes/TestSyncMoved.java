/**
 * A thread blocked entering a synchronized method while a collection moves the object
 * unlocks that object when it returns; and static synchronized methods exclude each
 * other even if nothing has asked for their class's Class object.
 */
public class TestSyncMoved {
    static Object sink;
    int entered;
    boolean held;

    synchronized void hold(Thread other) throws Exception {
        other.start();
        while (other.getState() != Thread.State.BLOCKED) Thread.sleep(1);
        for (int k = 0; k < 3; k++) { for (int n = 0; n < 200; n++) sink = new int[64 << 10]; System.gc(); }
    }
    synchronized void enter() { entered++; held = Thread.holdsLock(this); }

    /** The number of rounds where the lock was not free afterwards. */
    static int moved() throws Exception {
        int bad = 0;
        for (int round = 0; round < 10; round++) {
            for (int n = 0; n < 50; n++) sink = new int[1000];
            TestSyncMoved o = new TestSyncMoved();
            Thread blocked = new Thread(o::enter);
            o.hold(blocked);
            blocked.join(5000);
            Thread after = new Thread(o::enter);
            after.setDaemon(true);
            after.start();
            after.join(2000);
            if (after.isAlive() || o.entered != 2 || !o.held) bad++;
        }
        return bad;
    }

    static class Counter {
        static int count;
        static synchronized void add() { int c = count; for (int k = 0; k < 20; k++) c++; count = c - 19; }
    }
    static int excluded() throws Exception {
        Thread[] ts = new Thread[4];
        for (int n = 0; n < ts.length; n++) { ts[n] = new Thread(() -> { for (int k = 0; k < 50000; k++) Counter.add(); }); ts[n].start(); }
        for (Thread t : ts) t.join();
        return Counter.count;
    }

    /** 0 if both hold. */
    public static int run() throws Exception {
        int count = excluded(), bad = moved();
        System.out.println("excluded " + count);
        System.out.println("lock not free " + bad);
        return bad + (count == 200000 ? 0 : 1);
    }

    public static void main(String[] a) throws Exception {
        run();
        System.exit(0);
    }
}
