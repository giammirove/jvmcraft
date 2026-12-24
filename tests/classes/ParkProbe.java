import java.util.concurrent.locks.LockSupport;
public class ParkProbe {
    // parkNanos(100us) x N should take roughly N*100us if park sleeps; ~0 if it's a no-op.
    public static int test() {
        int N = 1000;
        long t0 = System.nanoTime();
        for (int i = 0; i < N; i++) LockSupport.parkNanos(100_000L); // 100us each
        long elapsedMs = (System.nanoTime() - t0) / 1_000_000L;
        // Real: ~100ms (1000*100us). No-op park: ~0-5ms. Assert it actually slept.
        return elapsedMs >= 20 ? 1 : (int)-elapsedMs - 1000; // <0 (encodes elapsed) if too fast
    }
    public static void main(String[] a) { System.out.println("parkElapsedOK=" + test()); }
}
