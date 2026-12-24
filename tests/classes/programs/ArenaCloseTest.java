import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.util.concurrent.atomic.AtomicInteger;

/** Closing a shared arena while other threads read, write and copy its memory: each gets an exception. */
public class ArenaCloseTest {
    static final int SIZE = 40000;
    static final AtomicInteger closed = new AtomicInteger(), other = new AtomicInteger();

    static long read(MemorySegment s) {
        long sum = 0;
        for (long i = 0; i < SIZE; i += 8) sum += s.get(ValueLayout.JAVA_INT, i) + s.get(ValueLayout.JAVA_LONG, i);
        return sum;
    }
    static void write(MemorySegment s) {
        for (long i = 0; i < SIZE; i += 4) s.set(ValueLayout.JAVA_FLOAT, i, i);
    }
    static void copy(MemorySegment from, MemorySegment to) {
        for (int i = 0; i < 200; i++) MemorySegment.copy(from, 0, to, 0, SIZE);
    }

    static Thread start(Runnable access, AtomicInteger count) {
        Thread thread = new Thread(() -> {
            try {
                while (true) { access.run(); count.incrementAndGet(); }
            } catch (IllegalStateException e) {
                closed.incrementAndGet();
            } catch (Throwable e) {
                other.incrementAndGet();
                e.printStackTrace();
            }
        });
        thread.start();
        return thread;
    }

    public static void main(String[] args) throws Exception {
        for (int round = 0; round < 50; round++) {
            Arena arena = Arena.ofShared();
            MemorySegment a = arena.allocate(SIZE, 8), b = arena.allocate(SIZE, 8);
            AtomicInteger count = new AtomicInteger();
            Thread[] threads = {start(() -> read(a), count), start(() -> read(b), count), start(() -> write(a), count), start(() -> copy(a, b), count)};
            while (count.get() < 40) Thread.onSpinWait();
            while (true) {
                try { arena.close(); break; } catch (IllegalStateException e) { /* a copy holds it */ }
            }
            for (Thread thread : threads) thread.join();
        }
        System.out.println("closed " + closed + ", other " + other);
    }
}
