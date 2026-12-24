import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.BooleanSupplier;

public class TestCompletableFuture {
    static AtomicBoolean callbackRan = new AtomicBoolean(false);

    // Basic: complete triggers handle callback (single thread)
    public static int test() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        cf.handle((result, ex) -> {
            callbackRan.set(true);
            return null;
        });
        boolean completed = cf.complete(42);
        if (!completed) return -1;
        if (!callbackRan.get()) return -2;
        return 1;
    }

    // get() returns value after complete()
    public static int testGetAfterComplete() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        cf.complete(99);
        try {
            Integer val = cf.get();
            return val == 99 ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // thenRun fires after complete
    public static int testThenRun() {
        AtomicBoolean ran = new AtomicBoolean(false);
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        cf.thenRun(() -> ran.set(true));
        cf.complete(1);
        return ran.get() ? 1 : -3;
    }

    // thenApply transforms the value
    public static int testThenApply() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        CompletableFuture<Integer> doubled = cf.thenApply(x -> x * 2);
        cf.complete(21);
        try {
            return doubled.get() == 42 ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // thenAccept consumes value
    public static int testThenAccept() {
        AtomicInteger captured = new AtomicInteger(0);
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        cf.thenAccept(v -> captured.set(v));
        cf.complete(77);
        return captured.get() == 77 ? 1 : -1;
    }

    // handle gets both result and exception
    public static int testHandleWithResult() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        CompletableFuture<String> handled = cf.handle((r, ex) -> {
            if (ex != null) return "error";
            return "ok:" + r;
        });
        cf.complete(5);
        try {
            return "ok:5".equals(handled.get()) ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // completeExceptionally triggers handle with exception
    public static int testCompleteExceptionally() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        AtomicBoolean gotException = new AtomicBoolean(false);
        cf.handle((r, ex) -> {
            if (ex != null) gotException.set(true);
            return null;
        });
        cf.completeExceptionally(new RuntimeException("test"));
        return gotException.get() ? 1 : -1;
    }

    // thenCompose (flatMap)
    public static int testThenCompose() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        CompletableFuture<Integer> composed = cf.thenCompose(x ->
            CompletableFuture.completedFuture(x + 10)
        );
        cf.complete(5);
        try {
            return composed.get() == 15 ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // allOf waits for multiple futures
    public static int testAllOf() {
        CompletableFuture<Integer> cf1 = new CompletableFuture<>();
        CompletableFuture<Integer> cf2 = new CompletableFuture<>();
        CompletableFuture<Void> all = CompletableFuture.allOf(cf1, cf2);
        cf1.complete(1);
        cf2.complete(2);
        try {
            all.get();
            return (cf1.get() == 1 && cf2.get() == 2) ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // Register callback AFTER complete (should still fire)
    public static int testCallbackAfterComplete() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        cf.complete(10);
        AtomicInteger val = new AtomicInteger(0);
        cf.thenAccept(v -> val.set(v));
        return val.get() == 10 ? 1 : -1;
    }

    // Chain of thenApply
    public static int testChain() {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        CompletableFuture<String> result = cf
            .thenApply(x -> x + 1)
            .thenApply(x -> x * 2)
            .thenApply(x -> "result=" + x);
        cf.complete(5);
        try {
            return "result=12".equals(result.get()) ? 1 : -1;
        } catch (Exception e) {
            return -2;
        }
    }

    // Cross-thread: complete on Thread, callback fires
    public static int testCrossThreadComplete() throws Exception {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        AtomicInteger received = new AtomicInteger(0);
        cf.thenAccept(v -> received.set(v));

        Thread t = new Thread(() -> cf.complete(42));
        t.start();
        t.join(5000);

        // Give callback a moment to fire
        Thread.sleep(50);
        return received.get() == 42 ? 1 : -1;
    }

    // Cross-thread: wait on get() while another thread completes
    public static int testCrossThreadGet() throws Exception {
        CompletableFuture<Integer> cf = new CompletableFuture<>();
        AtomicInteger result = new AtomicInteger(0);

        Thread waiter = new Thread(() -> {
            try {
                result.set(cf.get());
            } catch (Exception e) {
                result.set(-99);
            }
        });
        waiter.start();

        // Let waiter park
        Thread.sleep(100);
        cf.complete(55);
        waiter.join(5000);

        return result.get() == 55 ? 1 : -1;
    }

    // Simulates ProcessImpl pattern: Condition.await + signalAll from another thread
    public static int testConditionSignalCrossThread() throws Exception {
        java.util.concurrent.locks.ReentrantLock lock = new java.util.concurrent.locks.ReentrantLock();
        java.util.concurrent.locks.Condition cond = lock.newCondition();
        AtomicBoolean done = new AtomicBoolean(false);
        AtomicInteger result = new AtomicInteger(0);

        // Waiter thread (like main in ProcessImpl.waitFor)
        Thread waiter = new Thread(() -> {
            lock.lock();
            try {
                while (!done.get()) {
                    cond.await();
                }
                result.set(1);
            } catch (Exception e) {
                result.set(-1);
            } finally {
                lock.unlock();
            }
        });
        waiter.start();

        // Let waiter park
        Thread.sleep(100);

        // Signaler (like process reaper calling condition.signalAll)
        lock.lock();
        try {
            done.set(true);
            cond.signalAll();
        } finally {
            lock.unlock();
        }

        waiter.join(5000);
        return result.get() == 1 ? 1 : -1;
    }

    // Simplest cross-thread test: synchronized + Object.wait/notify
    public static int testWaitNotify() throws Exception {
        Object lock = new Object();
        AtomicBoolean done = new AtomicBoolean(false);
        AtomicInteger result = new AtomicInteger(0);

        Thread waiter = new Thread(() -> {
            synchronized (lock) {
                try {
                    while (!done.get()) {
                        lock.wait();
                    }
                    result.set(1);
                } catch (Exception e) {
                    result.set(-2);
                }
            }
        });
        waiter.start();
        Thread.sleep(100);

        synchronized (lock) {
            done.set(true);
            lock.notifyAll();
        }

        // Wait for waiter to finish (sleep instead of join to avoid join bugs)
        Thread.sleep(200);
        return result.get() == 1 ? 1 : result.get();
    }

    // ── Worldgen "prepare spawn area" shape: a self-drained executor + a CF whose
    //    dependent must run ON that executor to flip the wait predicate ──────────
    // Mirrors MinecraftServer.prepareLevels exactly (BlockableEventLoop.managedBlock):
    //   while (!pred.getAsBoolean()) { if (!pollTask()) waitForTasks(); }
    // where pred reads a counter that only increments when a chunk future's
    // dependent stage runs, and that dependent is posted to the SERVER's own task
    // queue (the executor the blocked thread is draining). A worker thread completes
    // the base future; if our VM fails to run the executor-posted dependent (or the
    // completion doesn't wake/flip the predicate), the loop spins forever — the
    // terminal worldgen livelock (project_worldgen_stall dig 12). The Rust harness
    // runs this under a watchdog so a reproduced livelock FAILS in seconds.

    // A minimal ReentrantBlockableEventLoop analog: a task mailbox the owner drains.
    static final class SelfDrainedExecutor implements Executor {
        final ConcurrentLinkedQueue<Runnable> mailbox = new ConcurrentLinkedQueue<>();
        public void execute(Runnable r) { mailbox.add(r); }
        boolean pollTask() {                       // MinecraftServer.pollTask analog
            Runnable r = mailbox.poll();
            if (r == null) return false;
            r.run();
            return true;
        }
        // BlockableEventLoop.managedBlock: spin/drain until the predicate holds.
        void managedBlock(BooleanSupplier pred) {
            long spins = 0;
            while (!pred.getAsBoolean()) {
                if (!pollTask()) {
                    // No task to run and predicate still false: yield instead of a
                    // hard busy-spin so the watchdog thread gets CPU. In the real
                    // server this is waitForTasks() (park until a task arrives).
                    Thread.onSpinWait();
                    spins++;
                    if (spins > 500_000_000L) return; // safety escape (test asserts pred)
                }
            }
        }
    }

    public static int testSelfDrainedExecutorCompletion() throws Exception {
        SelfDrainedExecutor server = new SelfDrainedExecutor();
        AtomicInteger tickingGenerated = new AtomicInteger(0);
        final int target = 25;

        // Schedule `target` "chunk load" futures. Each base future is completed by a
        // WORKER thread; its dependent (increment the ticking counter) is posted back
        // to the SERVER executor via thenAcceptAsync(fn, server) — so the increment
        // only happens when the server drains its own mailbox in managedBlock.
        for (int i = 0; i < target; i++) {
            CompletableFuture<Integer> base = new CompletableFuture<>();
            base.thenAcceptAsync(v -> tickingGenerated.incrementAndGet(), server);
            final int id = i;
            Thread worker = new Thread(() -> {
                // simulate a little async work then complete on the worker thread
                try { Thread.sleep(1); } catch (InterruptedException e) {}
                base.complete(id);
            });
            worker.setDaemon(true);
            worker.start();
        }

        // Server thread blocks until all chunks are "ticking" — exactly the
        // prepareLevels wait. If the executor-posted dependents never run (or their
        // completion isn't observed), this never returns and the watchdog fires.
        server.managedBlock(() -> tickingGenerated.get() >= target);

        return tickingGenerated.get() == target ? 1 : -tickingGenerated.get();
    }

    // Closer to the real chunk-status pipeline: each chunk advances through a
    // MULTI-STAGE thenComposeAsync chain that HOPS between a worker executor and the
    // server executor (empty→structure→…→full→ticking). The base future is completed
    // off-thread; each stage's compose posts the next stage to the OTHER executor.
    // The final stage (on the server executor) increments the ticking counter that
    // the server's managedBlock predicate reads. This is the executor-hopping shape
    // MinecraftServer/ChunkMap actually uses; if our VM drops a compose stage that
    // crosses executors mid-chain, the counter never reaches target → livelock.
    static final class Worker implements Executor {
        final ConcurrentLinkedQueue<Runnable> q = new ConcurrentLinkedQueue<>();
        volatile boolean stop = false;
        Thread thread;
        void start() {
            thread = new Thread(() -> {
                while (!stop) {
                    Runnable r = q.poll();
                    if (r != null) r.run(); else Thread.onSpinWait();
                }
            });
            thread.setDaemon(true);
            thread.start();
        }
        public void execute(Runnable r) { q.add(r); }
    }

    public static int testExecutorHoppingChunkStatus() throws Exception {
        SelfDrainedExecutor server = new SelfDrainedExecutor();
        Worker worker = new Worker();
        worker.start();
        AtomicInteger ticking = new AtomicInteger(0);
        final int target = 20;

        for (int i = 0; i < target; i++) {
            CompletableFuture<Integer> base = new CompletableFuture<>();
            // status chain: worker → server → worker → server (executor hops), then
            // the final stage on the server executor bumps the ticking counter.
            base.thenApplyAsync(v -> v + 1, worker)
                .thenApplyAsync(v -> v + 1, server)
                .thenApplyAsync(v -> v + 1, worker)
                .thenAcceptAsync(v -> ticking.incrementAndGet(), server);
            final int id = i;
            Thread t = new Thread(() -> {
                try { Thread.sleep(1); } catch (InterruptedException e) {}
                base.complete(id);
            });
            t.setDaemon(true);
            t.start();
        }

        server.managedBlock(() -> ticking.get() >= target);
        worker.stop = true;
        return ticking.get() == target ? 1 : -ticking.get();
    }

    // ── ReentrantBlockableEventLoop counter-leak-on-exception (the REAL worldgen
    //    root-cause candidate, dig 12d) ──────────────────────────────────────────
    // MinecraftServer.haveTime() = runningTask() || nanoTime() < deadline, where
    // runningTask() = (this.b != 0) and b is a reentrancy depth managed by runTask:
    //   void runTask(r){ this.b++; try { super.runTask(r); } finally { this.b--; } }
    // waitUntilNextTick spins `while(haveTime())`; if a run task THROWS and our
    // interpreter skips the finally's `b--` (exception-table "any" handler), b leaks
    // non-zero → runningTask() true forever → haveTime() true forever → infinite
    // spin (the terminal worldgen livelock). This models exactly that: increment a
    // depth counter, run a task that throws, decrement in finally, and assert the
    // counter is back to 0. If our VM drops the finally decrement on the throw path,
    // the counter leaks and this returns != 1.
    static int reentrancyDepth = 0;

    static void runTaskThatThrows(Runnable r) {
        reentrancyDepth++;
        try {
            r.run();                     // throws
        } finally {
            reentrancyDepth--;           // MUST run even when r.run() throws
        }
    }

    public static int testRunTaskCounterLeakOnException() {
        reentrancyDepth = 0;
        // Run many tasks that throw; each must leave the depth counter at 0 via the
        // finally. A single skipped decrement leaves it non-zero → livelock analog.
        for (int i = 0; i < 100; i++) {
            try {
                runTaskThatThrows(() -> { throw new RuntimeException("task boom"); });
            } catch (RuntimeException e) {
                // caught OUTSIDE runTask, like the event loop's caller
            }
        }
        // haveTime()'s runningTask() reads exactly this counter; it must be 0 now.
        return reentrancyDepth == 0 ? 1 : -reentrancyDepth;
    }

    // Reentrant variant: a task that itself runs a nested throwing task (the event
    // loop draining a task while already inside runTask). Both finally decrements
    // must fire so the depth returns to 0.
    public static int testReentrantRunTaskCounterLeak() {
        reentrancyDepth = 0;
        for (int i = 0; i < 50; i++) {
            try {
                runTaskThatThrows(() -> {
                    try {
                        runTaskThatThrows(() -> { throw new RuntimeException("inner"); });
                    } catch (RuntimeException inner) { /* caught inside outer task */ }
                    throw new RuntimeException("outer");
                });
            } catch (RuntimeException e) { /* caught by loop */ }
        }
        return reentrancyDepth == 0 ? 1 : -reentrancyDepth;
    }
}
