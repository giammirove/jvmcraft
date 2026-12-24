import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.CountDownLatch;

/**
 * Threading tests adapted from OpenJDK test patterns.
 * Each method returns 1 on success, negative on specific failure.
 */
public class TestThreading {

    // 1. Basic thread start + join
    public static int testStartJoin() throws Exception {
        AtomicBoolean ran = new AtomicBoolean(false);
        Thread t = new Thread(() -> ran.set(true));
        t.start();
        t.join();
        return ran.get() ? 1 : -1;
    }

    // 2. Thread.isAlive lifecycle
    public static int testIsAlive() throws Exception {
        Thread t = new Thread(() -> {
            try { Thread.sleep(100); } catch (Exception e) {}
        });
        if (t.isAlive()) return -1; // not started yet
        t.start();
        if (!t.isAlive()) return -2; // should be alive after start
        t.join();
        if (t.isAlive()) return -3; // should be dead after join
        return 1;
    }

    // 3. synchronized mutual exclusion
    public static int testSynchronizedMutex() throws Exception {
        Object lock = new Object();
        AtomicInteger counter = new AtomicInteger(0);
        int iterations = 1000;

        Thread t1 = new Thread(() -> {
            for (int i = 0; i < iterations; i++) {
                synchronized (lock) { counter.incrementAndGet(); }
            }
        });
        Thread t2 = new Thread(() -> {
            for (int i = 0; i < iterations; i++) {
                synchronized (lock) { counter.incrementAndGet(); }
            }
        });
        t1.start(); t2.start();
        t1.join(); t2.join();
        return counter.get() == 2 * iterations ? 1 : -1;
    }

    // 4. Object.wait/notify basic handshake
    public static int testWaitNotifyBasic() throws Exception {
        Object lock = new Object();
        AtomicInteger state = new AtomicInteger(0);

        Thread waiter = new Thread(() -> {
            synchronized (lock) {
                state.set(1); // signal ready
                try { lock.wait(); } catch (InterruptedException e) { return; }
                state.set(2); // signal woke
            }
        });
        waiter.start();

        // Wait for waiter to be ready
        while (state.get() != 1) Thread.sleep(10);
        Thread.sleep(50); // ensure it's in wait()

        synchronized (lock) { lock.notify(); }
        waiter.join();
        return state.get() == 2 ? 1 : -2;
    }

    // 5. notifyAll wakes multiple waiters
    public static int testNotifyAll() throws Exception {
        Object lock = new Object();
        AtomicInteger woken = new AtomicInteger(0);
        int nThreads = 3;

        Thread[] threads = new Thread[nThreads];
        AtomicInteger ready = new AtomicInteger(0);

        for (int i = 0; i < nThreads; i++) {
            threads[i] = new Thread(() -> {
                synchronized (lock) {
                    ready.incrementAndGet();
                    try { lock.wait(); } catch (InterruptedException e) { return; }
                    woken.incrementAndGet();
                }
            });
            threads[i].start();
        }

        // Wait for all to be waiting
        while (ready.get() < nThreads) Thread.sleep(10);
        Thread.sleep(50);

        synchronized (lock) { lock.notifyAll(); }
        for (Thread t : threads) t.join();
        return woken.get() == nThreads ? 1 : -woken.get();
    }

    // 6. AtomicInteger concurrent increment
    public static int testAtomicIncrement() throws Exception {
        AtomicInteger ai = new AtomicInteger(0);
        int perThread = 10000;
        int nThreads = 4;

        Thread[] threads = new Thread[nThreads];
        for (int i = 0; i < nThreads; i++) {
            threads[i] = new Thread(() -> {
                for (int j = 0; j < perThread; j++) ai.incrementAndGet();
            });
            threads[i].start();
        }
        for (Thread t : threads) t.join();
        return ai.get() == nThreads * perThread ? 1 : -1;
    }

    // 7. Thread.sleep minimum duration
    public static int testSleepDuration() throws Exception {
        long start = System.nanoTime();
        Thread.sleep(100);
        long elapsed = (System.nanoTime() - start) / 1_000_000;
        // Should sleep at least 90ms (allow 10ms early wakeup)
        return elapsed >= 90 ? 1 : -1;
    }

    // 8. Producer-consumer with wait/notify
    public static int testProducerConsumer() throws Exception {
        Object lock = new Object();
        AtomicInteger buffer = new AtomicInteger(-1);
        AtomicBoolean produced = new AtomicBoolean(false);
        AtomicInteger result = new AtomicInteger(0);

        Thread consumer = new Thread(() -> {
            synchronized (lock) {
                while (!produced.get()) {
                    try { lock.wait(); } catch (InterruptedException e) { return; }
                }
                result.set(buffer.get());
            }
        });
        consumer.start();
        Thread.sleep(50);

        Thread producer = new Thread(() -> {
            synchronized (lock) {
                buffer.set(42);
                produced.set(true);
                lock.notify();
            }
        });
        producer.start();

        consumer.join();
        producer.join();
        return result.get() == 42 ? 1 : -1;
    }

    // 9. CountDownLatch coordination
    public static int testCountDownLatch() throws Exception {
        CountDownLatch latch = new CountDownLatch(3);
        AtomicInteger completed = new AtomicInteger(0);

        for (int i = 0; i < 3; i++) {
            new Thread(() -> {
                completed.incrementAndGet();
                latch.countDown();
            }).start();
        }

        latch.await();
        return completed.get() == 3 ? 1 : -1;
    }

    // 10. Reentrant synchronized (same thread enters monitor twice)
    public static int testReentrantSync() throws Exception {
        Object lock = new Object();
        AtomicInteger depth = new AtomicInteger(0);

        Thread t = new Thread(() -> {
            synchronized (lock) {
                depth.incrementAndGet();
                synchronized (lock) {
                    depth.incrementAndGet();
                }
            }
        });
        t.start();
        t.join();
        return depth.get() == 2 ? 1 : -1;
    }

    // 11. Thread.join with timeout (thread finishes before timeout)
    public static int testJoinTimeout() throws Exception {
        Thread t = new Thread(() -> {
            try { Thread.sleep(50); } catch (Exception e) {}
        });
        t.start();
        t.join(5000); // 5s timeout, thread finishes in 50ms
        return !t.isAlive() ? 1 : -1;
    }

    // 12. Multiple threads waiting, notify wakes exactly one
    public static int testNotifyOne() throws Exception {
        Object lock = new Object();
        AtomicInteger woken = new AtomicInteger(0);
        AtomicInteger ready = new AtomicInteger(0);

        Thread t1 = new Thread(() -> {
            synchronized (lock) {
                ready.incrementAndGet();
                try { lock.wait(); } catch (InterruptedException e) { return; }
                woken.incrementAndGet();
            }
        });
        Thread t2 = new Thread(() -> {
            synchronized (lock) {
                ready.incrementAndGet();
                try { lock.wait(); } catch (InterruptedException e) { return; }
                woken.incrementAndGet();
            }
        });
        t1.start(); t2.start();
        while (ready.get() < 2) Thread.sleep(10);
        Thread.sleep(50);

        // notify() should wake exactly one
        synchronized (lock) { lock.notify(); }
        Thread.sleep(100);
        int afterOne = woken.get();

        // notify() again for the second
        synchronized (lock) { lock.notify(); }
        t1.join(); t2.join();

        return (afterOne == 1 && woken.get() == 2) ? 1 : -1;
    }

    // 13. Thread.currentThread() identity in spawned thread
    public static int testCurrentThread() throws Exception {
        AtomicReference<Thread> captured = new AtomicReference<>(null);
        Thread t = new Thread(() -> captured.set(Thread.currentThread()));
        t.start();
        t.join();
        return (captured.get() == t) ? 1 : -1;
    }

    // 14. Volatile visibility across threads
    public static int testVolatileVisibility() throws Exception {
        // Use AtomicBoolean as a volatile boolean
        AtomicBoolean flag = new AtomicBoolean(false);
        AtomicInteger seen = new AtomicInteger(0);

        Thread writer = new Thread(() -> {
            try { Thread.sleep(50); } catch (Exception e) {}
            flag.set(true);
        });
        Thread reader = new Thread(() -> {
            while (!flag.get()) { /* spin */ }
            seen.set(1);
        });

        reader.start();
        writer.start();
        writer.join();
        reader.join(2000); // timeout in case reader never sees flag
        return seen.get() == 1 ? 1 : -1;
    }
}
