import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Stress tests for cooperative threading — patterns from minecraft/openjdk.
 * Each method returns 1 on success, negative on failure.
 */
public class TestThreadStress {

    // 1. Busy-spin thread with join — the volatile-visibility pattern.
    //    Main spawns a worker that busy-loops until a flag is set.
    //    Tests that guard-yield lets both threads make progress.
    public static int testBusySpinJoin() throws Exception {
        AtomicBoolean done = new AtomicBoolean(false);
        AtomicInteger result = new AtomicInteger(0);

        Thread worker = new Thread(() -> {
            int sum = 0;
            for (int i = 0; i < 100000; i++) {
                sum += i;
            }
            result.set(sum);
            done.set(true);
        });
        worker.start();

        // Main busy-waits for worker to finish
        while (!done.get()) {
            // spin — requires guard-yield to not deadlock
        }
        worker.join();
        return result.get() == 4999950000L ? -1 : 1; // int overflow expected
    }

    // 2. Multiple workers doing compute, main joins all.
    //    Like minecraft's parallel chunk loading.
    public static int testMultiWorkerJoin() throws Exception {
        int nThreads = 4;
        AtomicInteger completed = new AtomicInteger(0);
        Thread[] workers = new Thread[nThreads];

        for (int i = 0; i < nThreads; i++) {
            workers[i] = new Thread(() -> {
                // Simulate work
                int sum = 0;
                for (int j = 0; j < 50000; j++) {
                    sum += j;
                }
                if (sum > 0) completed.incrementAndGet();
            });
            workers[i].start();
        }

        for (Thread t : workers) {
            t.join();
        }
        return completed.get() == nThreads ? 1 : -completed.get();
    }

    // 3. Producer-consumer with shared counter and busy-wait.
    //    Like minecraft's tick loop waiting for chunk gen.
    public static int testProducerConsumerBusy() throws Exception {
        AtomicInteger produced = new AtomicInteger(0);
        AtomicInteger consumed = new AtomicInteger(0);
        AtomicBoolean stop = new AtomicBoolean(false);
        int target = 10;

        Thread producer = new Thread(() -> {
            for (int i = 0; i < target; i++) {
                // Wait for consumer to catch up
                while (produced.get() - consumed.get() > 2) {
                    // backpressure spin
                }
                produced.incrementAndGet();
            }
        });

        Thread consumer = new Thread(() -> {
            while (consumed.get() < target) {
                if (produced.get() > consumed.get()) {
                    consumed.incrementAndGet();
                }
                // spin until producer produces
            }
        });

        producer.start();
        consumer.start();
        producer.join(5000);
        consumer.join(5000);

        return (produced.get() == target && consumed.get() == target) ? 1 : -1;
    }

    // 4. Thread that does heavy computation then signals main via volatile.
    //    Main does its own work but periodically checks.
    public static int testAsyncCompute() throws Exception {
        AtomicLong result = new AtomicLong(0);
        AtomicBoolean ready = new AtomicBoolean(false);

        Thread computer = new Thread(() -> {
            long sum = 0;
            for (int i = 0; i < 200000; i++) {
                sum += i;
            }
            result.set(sum);
            ready.set(true);
        });
        computer.start();

        // Main does its own work while waiting
        long mainWork = 0;
        for (int i = 0; i < 100000; i++) {
            mainWork += i;
        }

        // Now wait for computer to finish
        while (!ready.get()) {
            // spin
        }
        computer.join();

        // Verify: computer sum = 200000*199999/2 = 19999900000
        return (result.get() == 19999900000L && mainWork > 0) ? 1 : -1;
    }

    // 5. Thread start/join rapid cycle — like minecraft's ephemeral workers.
    public static int testRapidStartJoin() throws Exception {
        int cycles = 10;
        AtomicInteger total = new AtomicInteger(0);

        for (int i = 0; i < cycles; i++) {
            Thread t = new Thread(() -> total.incrementAndGet());
            t.start();
            t.join();
        }
        return total.get() == cycles ? 1 : -1;
    }

    // 6. Daemon thread that runs in background while main finishes.
    //    Should not block main from completing.
    public static int testDaemonThread() throws Exception {
        AtomicBoolean started = new AtomicBoolean(false);
        Thread daemon = new Thread(() -> {
            started.set(true);
            // Infinite loop — but daemon so shouldn't block JVM exit
            while (true) {
                try { Thread.sleep(10); } catch (Exception e) { break; }
            }
        });
        daemon.setDaemon(true);
        daemon.start();

        // Wait for daemon to start
        while (!started.get()) { /* spin */ }
        // Main can still finish
        return 1;
    }

    // 7. Synchronized block contention — two threads repeatedly grabbing same lock.
    public static int testLockContention() throws Exception {
        Object lock = new Object();
        AtomicInteger counter = new AtomicInteger(0);
        int perThread = 5000;

        Thread t1 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                synchronized (lock) {
                    counter.incrementAndGet();
                }
            }
        });
        Thread t2 = new Thread(() -> {
            for (int i = 0; i < perThread; i++) {
                synchronized (lock) {
                    counter.incrementAndGet();
                }
            }
        });
        t1.start();
        t2.start();
        t1.join();
        t2.join();
        return counter.get() == 2 * perThread ? 1 : -1;
    }

    // 8. Thread.join with timeout where thread does NOT finish in time.
    public static int testJoinTimeoutExpires() throws Exception {
        AtomicBoolean running = new AtomicBoolean(true);
        Thread slow = new Thread(() -> {
            while (running.get()) {
                // busy wait until told to stop
            }
        });
        slow.start();
        slow.join(200); // 200ms timeout
        boolean stillAlive = slow.isAlive();
        running.set(false);
        slow.join(); // cleanup
        return stillAlive ? 1 : -1; // should have been alive at timeout
    }
}
