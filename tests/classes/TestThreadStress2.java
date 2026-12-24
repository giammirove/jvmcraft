import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.locks.ReentrantLock;
import java.util.concurrent.locks.LockSupport;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * Thread stress tests part 2 — patterns from minecraft and java.util.concurrent.
 * Each method returns 1 on success, negative on failure.
 */
public class TestThreadStress2 {

    // 1. ReentrantLock basic lock/unlock across threads
    public static int testReentrantLockBasic() throws Exception {
        ReentrantLock lock = new ReentrantLock();
        AtomicInteger counter = new AtomicInteger(0);
        int perThread = 5000;

        Thread t1 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                lock.lock();
                try { counter.incrementAndGet(); }
                finally { lock.unlock(); }
            }
        });
        Thread t2 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                lock.lock();
                try { counter.incrementAndGet(); }
                finally { lock.unlock(); }
            }
        });
        t1.start(); t2.start();
        t1.join(); t2.join();
        return counter.get() == 2 * perThread ? 1 : -1;
    }

    // 2. LockSupport.park/unpark handshake
    public static int testParkUnpark() throws Exception {
        AtomicInteger state = new AtomicInteger(0);
        Thread worker = new Thread(() -> {
            state.set(1); // ready
            LockSupport.park(); // wait for unpark
            state.set(2); // woke up
        });
        worker.start();
        while (state.get() != 1) { /* spin until ready */ }
        Thread.sleep(50); // ensure worker is parked
        LockSupport.unpark(worker);
        worker.join();
        return state.get() == 2 ? 1 : -1;
    }

    // 3. Multiple park/unpark cycles (minecraft's tick scheduling)
    public static int testParkUnparkCycles() throws Exception {
        AtomicInteger cycles = new AtomicInteger(0);
        AtomicBoolean stop = new AtomicBoolean(false);
        Thread worker = new Thread(() -> {
            while (!stop.get()) {
                LockSupport.park();
                if (!stop.get()) cycles.incrementAndGet();
            }
        });
        worker.start();
        Thread.sleep(10); // let worker start

        for (int i = 0; i < 5; i++) {
            LockSupport.unpark(worker);
            Thread.sleep(10); // give worker time to park again
        }
        stop.set(true);
        LockSupport.unpark(worker); // wake for final check
        worker.join();
        return cycles.get() >= 3 ? 1 : -cycles.get(); // at least 3 of 5 cycles
    }

    // 4. ConcurrentHashMap concurrent writes
    public static int testConcurrentHashMap() throws Exception {
        ConcurrentHashMap<Integer, Integer> map = new ConcurrentHashMap<>();
        int perThread = 1000;
        int nThreads = 4;
        Thread[] threads = new Thread[nThreads];

        for (int i = 0; i < nThreads; i++) {
            int start = i * perThread;
            threads[i] = new Thread(() -> {
                for (int j = start; j < start + perThread; j++) {
                    map.put(j, j * 2);
                }
            });
            threads[i].start();
        }
        for (Thread t : threads) t.join();
        return map.size() == nThreads * perThread ? 1 : -1;
    }

    // 5. LinkedBlockingQueue producer-consumer (minecraft's packet queue)
    public static int testBlockingQueue() throws Exception {
        LinkedBlockingQueue<Integer> queue = new LinkedBlockingQueue<>(10);
        int count = 20;
        AtomicInteger consumed = new AtomicInteger(0);

        Thread producer = new Thread(() -> {
            try {
                for (int i = 0; i < count; i++) {
                    queue.put(i);
                }
            } catch (InterruptedException e) {}
        });
        Thread consumer = new Thread(() -> {
            try {
                for (int i = 0; i < count; i++) {
                    queue.take();
                    consumed.incrementAndGet();
                }
            } catch (InterruptedException e) {}
        });

        producer.start();
        consumer.start();
        producer.join();
        consumer.join();
        return consumed.get() == count ? 1 : -1;
    }

    // 6. Thread handoff: one thread produces result, another consumes it via AtomicReference
    public static int testThreadHandoff() throws Exception {
        AtomicReference<String> result = new AtomicReference<>(null);
        Thread producer = new Thread(() -> {
            // Simulate some work
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 100; i++) sb.append('x');
            result.set(sb.toString());
        });
        producer.start();
        producer.join();
        String r = result.get();
        return (r != null && r.length() == 100) ? 1 : -1;
    }

    // 7. ReentrantLock with tryLock (non-blocking attempt)
    public static int testTryLock() throws Exception {
        ReentrantLock lock = new ReentrantLock();
        AtomicInteger acquired = new AtomicInteger(0);
        AtomicInteger failed = new AtomicInteger(0);

        // Lock from main thread
        lock.lock();

        Thread t = new Thread(() -> {
            if (lock.tryLock()) {
                acquired.incrementAndGet();
                lock.unlock();
            } else {
                failed.incrementAndGet();
            }
        });
        t.start();
        t.join();
        lock.unlock();

        // tryLock should have failed since main held the lock
        return failed.get() == 1 ? 1 : -1;
    }

    // 8. Thread interrupt during sleep
    public static int testInterruptSleep() throws Exception {
        AtomicBoolean interrupted = new AtomicBoolean(false);
        Thread sleeper = new Thread(() -> {
            try {
                Thread.sleep(10000); // long sleep
            } catch (InterruptedException e) {
                interrupted.set(true);
            }
        });
        sleeper.start();
        Thread.sleep(50); // let it start sleeping
        sleeper.interrupt();
        sleeper.join();
        return interrupted.get() ? 1 : -1;
    }

    // 9. Multiple threads writing to shared array (like minecraft chunk data)
    public static int testSharedArrayWrite() throws Exception {
        int[] data = new int[1000];
        int nThreads = 4;
        int perThread = 250;
        Thread[] threads = new Thread[nThreads];

        for (int i = 0; i < nThreads; i++) {
            int offset = i * perThread;
            threads[i] = new Thread(() -> {
                for (int j = 0; j < perThread; j++) {
                    data[offset + j] = offset + j;
                }
            });
            threads[i].start();
        }
        for (Thread t : threads) t.join();

        // Verify all values written correctly
        for (int i = 0; i < 1000; i++) {
            if (data[i] != i) return -1;
        }
        return 1;
    }

    // 10. Thread.join chains (A joins B, B joins C)
    public static int testJoinChain() throws Exception {
        AtomicInteger order = new AtomicInteger(0);
        Thread c = new Thread(() -> {
            while (order.get() < 2) { /* wait for B */ }
            order.set(3);
        });
        Thread b = new Thread(() -> {
            while (order.get() < 1) { /* wait for A */ }
            order.set(2);
            try { c.join(); } catch (Exception e) {}
        });
        Thread a = new Thread(() -> {
            order.set(1);
            try { b.join(); } catch (Exception e) {}
        });

        c.start(); b.start(); a.start();
        a.join();
        return order.get() == 3 ? 1 : -order.get();
    }

    // 11. Fair ReentrantLock ensures ordering
    public static int testFairLock() throws Exception {
        ReentrantLock lock = new ReentrantLock(true); // fair
        AtomicInteger counter = new AtomicInteger(0);
        int perThread = 2000;

        Thread t1 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                lock.lock();
                try { counter.incrementAndGet(); }
                finally { lock.unlock(); }
            }
        });
        Thread t2 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                lock.lock();
                try { counter.incrementAndGet(); }
                finally { lock.unlock(); }
            }
        });
        t1.start(); t2.start();
        t1.join(); t2.join();
        return counter.get() == 2 * perThread ? 1 : -1;
    }

    // 12. Volatile field visibility (actual volatile, not AtomicBoolean)
    static volatile boolean vflag = false;
    static int vresult = 0;

    public static int testRealVolatile() throws Exception {
        vflag = false;
        vresult = 0;

        Thread writer = new Thread(() -> {
            try { Thread.sleep(20); } catch (Exception e) {}
            vresult = 42;
            vflag = true;
        });
        Thread reader = new Thread(() -> {
            while (!vflag) { /* spin */ }
            if (vresult != 42) vresult = -1;
        });

        reader.start();
        writer.start();
        writer.join();
        reader.join(2000);
        return vresult == 42 ? 1 : -1;
    }
}
