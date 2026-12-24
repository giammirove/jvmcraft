package jdk.test.lib;

/// Minimal stand-in for the jtreg test library's Utils — just the surface the
/// fetched java/util/concurrent tests use. (Our code, not the real
/// jdk.test.lib.)
public final class Utils {
    private Utils() {}

    /// jtreg scales timeouts by -Dtest.timeout.factor; default factor 1.
    public static long adjustTimeout(long timeout) {
        double factor = 1.0;
        try {
            factor = Double.parseDouble(System.getProperty("test.timeout.factor", "1.0"));
        } catch (NumberFormatException ignored) {}
        return Math.round(timeout * factor);
    }
}
