import java.util.function.Supplier;

/**
 * The 14 programs of Are We Fast Yet, each with a fixed amount of work and
 * its own check of the result. The sizes take roughly 0.3 s on HotSpot -Xint, where
 * the program has a checked result for one (benchmarks/setup-benchmarks.sh fetches them).
 */
public class BenchAwfy {
    static void run(String name, int inner, Supplier<Benchmark> suite) {
        Timing.time(name, () -> {
            if (!suite.get().innerBenchmarkLoop(inner)) throw new IllegalStateException("wrong result");
            return 0;
        });
    }

    public static void main(String[] args) {
        run("Bounce", 1500, Bounce::new);
        run("List", 800, List::new);
        run("Mandelbrot", 500, Mandelbrot::new);
        run("NBody", 250000, NBody::new);
        run("Permute", 1000, Permute::new);
        run("Queens", 1200, Queens::new);
        run("Sieve", 2500, Sieve::new);
        run("Storage", 450, Storage::new);
        run("Towers", 400, Towers::new);
        run("CD", 100, CD::new);
        run("DeltaBlue", 12000, DeltaBlue::new);
        run("Havlak", 1, Havlak::new);
        run("Json", 25, Json::new);
        run("Richards", 20, Richards::new);
    }
}
