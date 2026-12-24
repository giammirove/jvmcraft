import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.locks.LockSupport;

/** The stacks of other threads: waiting, blocked, in native code, in loops, not started and ended. */
public class TestThreadDumps {
    static final Object LOCK = new Object();
    static volatile boolean stop;
    static volatile int sink;

    static void print(String what, StackTraceElement[] trace) {
        StringBuilder s = new StringBuilder(what).append(":");
        if (trace == null) s.append(" null");
        else for (StackTraceElement e : trace) {
            String c = e.toString();
            // How the class library waits isn't the point.
            if (e.getClassName().startsWith("java.") && !e.getClassName().equals("java.lang.Thread") && !e.isNativeMethod()) continue;
            s.append("\n  ").append(c.replaceAll("Lambda/0x[0-9a-f]{16}", "Lambda"));
        }
        System.out.println(s);
    }

    static void waits() {
        // On one line: HotSpot's interpreter is behind a monitorenter that waits.
        synchronized (LOCK) { while (!stop) try { LOCK.wait(); } catch (InterruptedException e) { } }
    }
    static void sleeps() { while (!stop) try { Thread.sleep(100_000); } catch (InterruptedException e) { } }
    static void parks() { while (!stop) LockSupport.park(); }
    static void deep(int n, Runnable r) { if (n == 0) r.run(); else deep(n - 1, r); }
    static void spins() {
        int i = 0;
        while (!stop)
            sink = i++;
    }

    static Thread start(String name, Runnable r) {
        Thread t = new Thread(r, name);
        t.start();
        return t;
    }
    static void await(Thread t, Thread.State state) throws Exception { while (t.getState() != state) Thread.sleep(1); }

    public static void main(String[] args) throws Exception {
        Thread waiting = start("waiting", TestThreadDumps::waits);
        Thread sleeping = start("sleeping", TestThreadDumps::sleeps);
        Thread parked = start("parked", () -> deep(3, TestThreadDumps::parks));
        await(waiting, Thread.State.WAITING); await(sleeping, Thread.State.TIMED_WAITING); await(parked, Thread.State.WAITING);
        Thread blocked;
        Thread fresh = new Thread(() -> { }, "fresh"), ended = start("ended", () -> { });
        ended.join();
        synchronized (LOCK) {
            blocked = start("blocked", TestThreadDumps::waits);
            await(blocked, Thread.State.BLOCKED);
            print("blocked", blocked.getStackTrace());
        }
        await(blocked, Thread.State.WAITING);
        for (Thread t : new Thread[] {waiting, sleeping, parked, fresh, ended}) print(t.getName(), t.getStackTrace());
        Map<Thread, StackTraceElement[]> all = Thread.getAllStackTraces();
        for (Thread t : new Thread[] {waiting, sleeping, parked, fresh, ended, Thread.currentThread()}) print("all " + t.getName(), all.get(t));

        // While they run, compiled or not, each trace is one that they can have.
        Thread[] running = new Thread[3];
        for (int i = 0; i < running.length; i++) running[i] = start("running", () -> deep(20, TestThreadDumps::spins));
        int bad = 0, seen = 0;
        for (long end = System.nanoTime() + 400_000_000L; System.nanoTime() < end; ) {
            for (Thread t : running) {
                StackTraceElement[] trace = t.getStackTrace();
                if (trace.length == 0 || !trace[0].getMethodName().equals("spins")) continue;
                seen++;
                int line = trace[0].getLineNumber();
                long deep = Arrays.stream(trace).filter(e -> e.getMethodName().equals("deep")).count();
                if (line < 31 || line > 33 || deep != 21 || !trace[trace.length - 1].getMethodName().equals("run")) { if (bad++ == 0) print("bad", trace); }
            }
        }
        System.out.println("running: " + (seen > 0) + " " + bad);
        stop = true;
        synchronized (LOCK) { LOCK.notifyAll(); }
        sleeping.interrupt();
        LockSupport.unpark(parked);
        for (Thread t : running) t.join();
        for (Thread t : new Thread[] {waiting, sleeping, parked, blocked}) { t.join(); print("ended", t.getStackTrace()); }
    }
}
