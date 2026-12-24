import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Runs a test again and again until that has taken 100 ms, and prints the mean time of one run: that
 * of a few microseconds could not be told from a disturbance. The time of the very first run, with
 * the warm-up, is behind it.
 */
public class Timing {
    private static final long LEAST = 100_000_000;

    public interface Body { long run() throws Throwable; }
    public interface Before { void run() throws Throwable; }

    public static void time(String name, Body body) { run(name, false, body); }

    /** `before` isn't timed. The body has to have the same result each time. */
    public static void time(String name, Before before, Body body) {
        run(name, true, () -> {
            before.run();
            long start = System.nanoTime();
            result = body.run();
            return System.nanoTime() - start;
        });
    }

    /** `part` does everything once, and says how many nanoseconds count. */
    public static void timePart(String name, Body part) { run(name, true, part); }

    private static long result;
    private static Map<String, Runnable> collected;

    /** The tests that `main` would run, by their names. */
    static Map<String, Runnable> collect(Before main) throws Throwable {
        collected = new LinkedHashMap<>();
        main.run();
        var tests = collected;
        collected = null;
        return tests;
    }

    private static void run(String name, boolean isPart, Body body) {
        if (collected == null) measure(name, isPart, body);
        else collected.put(name, () -> measure(name, isPart, body));
    }

    private static void measure(String name, boolean isPart, Body body) {
        try {
            result = 0;
            long start = System.nanoTime(), value = body.run(), first = isPart ? value : System.nanoTime() - start;
            long expected = isPart ? result : value, total = first, runs = 1, together = 1;
            while (total < LEAST) {
                boolean isSame = true;
                if (isPart) {
                    total += body.run();
                    isSame = result == expected;
                } else {
                    // More of them at a time, so that reading the clock doesn't count.
                    together = Math.min(2 * together, (LEAST - total) / Math.max(1, total / runs) + 1);
                    start = System.nanoTime();
                    for (long i = 0; i < together; i++) isSame &= body.run() == expected;
                    total += System.nanoTime() - start;
                }
                runs += together;
                if (!isSame) throw new IllegalStateException("another result");
            }
            System.out.println(name + ": " + milliseconds((double) total / runs) + " ms (first " + milliseconds(first) + " ms, result=" + expected + ")");
        } catch (Throwable t) {
            System.out.println(name + ": FAILED " + t);
        }
    }

    /** With six decimals. */
    private static String milliseconds(double nanoseconds) {
        long n = Math.round(nanoseconds);
        return n / 1_000_000 + "." + Long.toString(1_000_000 + n % 1_000_000).substring(1);
    }
}
