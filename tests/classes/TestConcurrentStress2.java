import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

/**
 * Stress tests for concurrent JVM operations that exercise:
 * - Volatile field access (AtomicInteger, AtomicReference)
 * - CAS operations on shared objects
 * - Array volatile access (ConcurrentHashMap pattern)
 * - Producer/consumer with BlockingQueue
 * - Shared object field writes from multiple threads
 */
public class TestConcurrentStress2 {

    static volatile int failures = 0;

    // Test 1: AtomicInteger increment from multiple threads
    public static int testAtomicIncrement() {
        AtomicInteger counter = new AtomicInteger(0);
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 1000; i++) {
                    counter.incrementAndGet();
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        return counter.get() == 4000 ? 0 : 1;
    }

    // Test 2: AtomicReference CAS from multiple threads
    public static int testAtomicReferenceCAS() {
        AtomicReference<String> ref = new AtomicReference<>("initial");
        Thread[] threads = new Thread[4];
        AtomicInteger successCount = new AtomicInteger(0);
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 100; i++) {
                    String expected = ref.get();
                    String newVal = "thread" + tid + "_" + i;
                    if (ref.compareAndSet(expected, newVal)) {
                        successCount.incrementAndGet();
                    }
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        // At least some CAS should succeed
        return successCount.get() > 0 ? 0 : 1;
    }

    // Test 3: Concurrent array writes (each thread owns a range)
    public static int testConcurrentArrayWrite() {
        int[] shared = new int[4000];
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                int base = tid * 1000;
                for (int i = 0; i < 1000; i++) {
                    shared[base + i] = tid * 1000 + i;
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        int fails = 0;
        for (int t = 0; t < 4; t++) {
            for (int i = 0; i < 1000; i++) {
                if (shared[t * 1000 + i] != t * 1000 + i) fails++;
            }
        }
        return fails;
    }

    // Test 4: ConcurrentLinkedQueue producer/consumer
    public static int testConcurrentQueue() {
        ConcurrentLinkedQueue<Integer> queue = new ConcurrentLinkedQueue<>();
        AtomicInteger produced = new AtomicInteger(0);
        AtomicInteger consumed = new AtomicInteger(0);

        Thread producer = new Thread(() -> {
            for (int i = 0; i < 500; i++) {
                queue.offer(i);
                produced.incrementAndGet();
            }
        });

        Thread consumer = new Thread(() -> {
            int count = 0;
            while (count < 500) {
                Integer val = queue.poll();
                if (val != null) {
                    consumed.incrementAndGet();
                    count++;
                } else {
                    Thread.yield();
                }
            }
        });

        producer.start();
        consumer.start();
        try { producer.join(); consumer.join(); } catch (InterruptedException e) {}
        return (produced.get() == 500 && consumed.get() == 500) ? 0 : 1;
    }

    // Test 5: Shared object field writes (tests putfield concurrency)
    static class Counter {
        int value;
        synchronized void increment() { value++; }
        synchronized int get() { return value; }
    }

    public static int testSynchronizedCounter() {
        Counter counter = new Counter();
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 1000; i++) {
                    counter.increment();
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        int got = counter.get();
        if (got != 4000) {
            System.err.println("[SYNC_COUNTER] expected=4000 got=" + got + " lost=" + (4000 - got));
        }
        return got == 4000 ? 0 : 1;
    }

    // Test 6: Multiple threads creating and using lambdas concurrently
    static final java.util.List<String> LAMBDA_BAD = new java.util.ArrayList<String>();
    static final Object LAMBDA_LOCK = new Object();
    public static int testConcurrentLambdaCreation() {
        AtomicInteger sum = new AtomicInteger(0);
        AtomicInteger negatives = new AtomicInteger(0);
        AtomicInteger oks = new AtomicInteger(0);
        AtomicInteger throws_ = new AtomicInteger(0);
        synchronized (LAMBDA_LOCK) { LAMBDA_BAD.clear(); }
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 200; i++) {
                    final int fi = i;
                    try {
                        java.util.function.IntSupplier supplier = () -> tid + fi;
                        int val = supplier.getAsInt();
                        oks.incrementAndGet();
                        if (val >= 0) sum.incrementAndGet();
                        else negatives.incrementAndGet();
                    } catch (Throwable th) {
                        throws_.incrementAndGet();
                        synchronized (LAMBDA_LOCK) {
                            StringBuilder s = new StringBuilder();
                            s.append(th.getClass().getName()).append(": ").append(th.getMessage());
                            StackTraceElement[] tr = th.getStackTrace();
                            int max = Math.min(tr.length, 6);
                            for (int k = 0; k < max; k++) {
                                s.append("\n    at ").append(tr[k].getClassName())
                                 .append('.').append(tr[k].getMethodName())
                                 .append(':').append(tr[k].getLineNumber());
                            }
                            LAMBDA_BAD.add("tid=" + tid + " i=" + fi + " " + s);
                        }
                    }
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        int s = sum.get(), o = oks.get(), n = negatives.get(), th = throws_.get();
        if (s != 800) {
            System.err.println("[LAMBDA_DIAG] sum=" + s + " oks=" + o
                + " negatives=" + n + " throws=" + th);
            synchronized (LAMBDA_LOCK) {
                int max = Math.min(LAMBDA_BAD.size(), 20);
                for (int k = 0; k < max; k++) {
                    System.err.println("[LAMBDA_THROW] " + LAMBDA_BAD.get(k));
                }
            }
        }
        return s == 800 ? 0 : 1;
    }

    // Test 7: CopyOnWriteArrayList (tests array volatile replacement)
    public static int testCopyOnWriteList() {
        CopyOnWriteArrayList<String> list = new CopyOnWriteArrayList<>();
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 50; i++) {
                    list.add("item_" + tid + "_" + i);
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        return list.size() == 200 ? 0 : 1;
    }
}
