import java.util.Arrays;

/**
 * Runs the tests of a benchmark again and again in one process, for so many seconds and at least so
 * many times: compilers need a while, and many tests only take a few milliseconds. With names, only
 * these tests, in this order.
 *
 *   java -cp local/benchmarks/classes Repeat BenchReal 3 5 registry_100K hashmap_50K
 */
public class Repeat {
    public static void main(String[] args) throws Throwable {
        var main = Class.forName(args[0]).getMethod("main", String[].class);
        var tests = Timing.collect(() -> main.invoke(null, (Object) new String[0]));
        var names = args.length > 3 ? Arrays.asList(args).subList(3, args.length) : tests.keySet();
        for (String name : names) if (!tests.containsKey(name)) throw new IllegalArgumentException("no test " + name);
        long end = System.nanoTime() + Long.parseLong(args[1]) * 1_000_000_000L;
        for (int left = Integer.parseInt(args[2]); left > 0 || System.nanoTime() < end; left--) {
            for (String name : names) tests.get(name).run();
        }
    }
}
