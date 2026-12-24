/**
 * World-generation hot patterns, reconstructed from a real Minecraft server
 * profile (park.log): the dominant methods were a Perlin/Simplex noise sampler
 * (esb.a, ~27%), an octave aggregator (dhu.*), and math leaves (ayz.a = floor,
 * lerp) plus binary search over a sorted double[] (DoubleArrayList.getDouble).
 *
 * These are pure floating-point + small-method-call + array-index patterns with
 * NO allocation in the hot loop — exactly the shape the interpreter must run
 * millions of times during terrain generation. The existing BenchReal suite has
 * no equivalent (it's collections/strings), which is why world-gen cost was
 * invisible to it.
 *
 * No lambdas, no streams — matches BenchReal style.
 */
public class BenchWorldGen {

    // ---- Math leaves (Mth.floor / lerp / smoothstep), the ayz.a family ----
    static int floor(double d) { int i = (int) d; return d < i ? i - 1 : i; }
    static double lerp(double t, double a, double b) { return a + t * (b - a); }
    static double fade(double t) { return t * t * t * (t * (t * 6 - 15) + 10); }

    // ---- Perlin gradient noise (the esb.a sampler) ----
    static final int[] PERM = new int[512];
    static {
        int[] p = new int[256];
        for (int i = 0; i < 256; i++) p[i] = i;
        // deterministic shuffle (LCG) — no Random dependency
        long seed = 0x9E3779B97F4A7C15L;
        for (int i = 255; i > 0; i--) {
            seed = seed * 6364136223846793005L + 1442695040888963407L;
            int j = (int) ((seed >>> 33) % (i + 1));
            int t = p[i]; p[i] = p[j]; p[j] = t;
        }
        for (int i = 0; i < 512; i++) PERM[i] = p[i & 255];
    }

    static double grad(int hash, double x, double y, double z) {
        int h = hash & 15;
        double u = h < 8 ? x : y;
        double v = h < 4 ? y : (h == 12 || h == 14 ? x : z);
        return ((h & 1) == 0 ? u : -u) + ((h & 2) == 0 ? v : -v);
    }

    static double noise(double x, double y, double z) {
        int X = floor(x) & 255, Y = floor(y) & 255, Z = floor(z) & 255;
        x -= floor(x); y -= floor(y); z -= floor(z);
        double u = fade(x), v = fade(y), w = fade(z);
        int A = PERM[X] + Y, AA = PERM[A] + Z, AB = PERM[A + 1] + Z;
        int B = PERM[X + 1] + Y, BA = PERM[B] + Z, BB = PERM[B + 1] + Z;
        return lerp(w,
            lerp(v, lerp(u, grad(PERM[AA], x, y, z), grad(PERM[BA], x - 1, y, z)),
                    lerp(u, grad(PERM[AB], x, y - 1, z), grad(PERM[BB], x - 1, y - 1, z))),
            lerp(v, lerp(u, grad(PERM[AA + 1], x, y, z - 1), grad(PERM[BA + 1], x - 1, y, z - 1)),
                    lerp(u, grad(PERM[AB + 1], x, y - 1, z - 1), grad(PERM[BB + 1], x - 1, y - 1, z - 1))));
    }

    // 1. Single-octave noise sampled over a column grid (esb.a pattern).
    static double benchNoiseSample() {
        double acc = 0;
        for (int i = 0; i < 2_000_000; i++) {
            acc += noise(i * 0.013, i * 0.027, i * 0.041);
        }
        return acc;
    }

    // 2. Octave summation — fBm with 8 octaves (dhu aggregator pattern).
    static double benchOctaveNoise() {
        double acc = 0;
        for (int i = 0; i < 200_000; i++) {
            double amp = 1, freq = 1, sum = 0;
            for (int oct = 0; oct < 8; oct++) {
                sum += noise(i * 0.01 * freq, oct * 0.5, i * 0.013 * freq) * amp;
                amp *= 0.5; freq *= 2;
            }
            acc += sum;
        }
        return acc;
    }

    // 3. Binary search over a sorted double[] (ayz.a + DoubleArrayList.getDouble).
    //    World-gen density functions binary-search spline knot arrays constantly.
    static int benchBinarySearch() {
        double[] knots = new double[257];
        for (int i = 0; i < knots.length; i++) knots[i] = i * 1.5 - 100.0;
        int hits = 0;
        for (int i = 0; i < 5_000_000; i++) {
            double target = (i * 0.37) % 285.0 - 100.0;
            int lo = 0, hi = knots.length;
            while (lo < hi) {
                int mid = (lo + hi) >>> 1;
                if (knots[mid] < target) lo = mid + 1; else hi = mid;
            }
            hits += lo;
        }
        return hits;
    }

    // 4. Math-intrinsic distance field — sqrt/sin/cos/cbrt (HotSpot intrinsics).
    //    World-gen density functions + the dhu$c$$Lambda.distance pattern lean
    //    on Math heavily; none of the other benches exercise Math at all.
    static double benchDistanceField() {
        double acc = 0;
        for (int i = 0; i < 3_000_000; i++) {
            double x = (i % 512) - 256, y = ((i / 512) % 512) - 256, z = (i % 97) - 48;
            double d = Math.sqrt(x * x + y * y + z * z);
            // warp it the way density functions do (sin/cos terms + cbrt)
            acc += Math.sin(d * 0.01) * Math.cos(x * 0.02) + Math.cbrt(d + 1.0);
        }
        return acc;
    }

    // 5. Long bit-packing — BlockPos.asLong / fromLong, the pervasive
    //    block-position encoding (26 bits X, 26 Z, 12 Y) used as map keys and
    //    in chunk storage. Pure long shift/mask, no allocation.
    static long benchBlockPosPack() {
        long sum = 0;
        for (int i = 0; i < 10_000_000; i++) {
            int x = (i * 7) & 0x3FFFFFF, y = (i * 3) & 0xFFF, z = (i * 5) & 0x3FFFFFF;
            // pack: X<<38 | Z<<12 | Y  (Minecraft BlockPos layout)
            long packed = (((long) x & 0x3FFFFFF) << 38)
                        | (((long) z & 0x3FFFFFF) << 12)
                        | ((long) y & 0xFFF);
            // unpack and recombine (what hashCode / neighbor lookups do)
            long ux = (packed << 0) >> 38;
            long uy = (packed << 52) >> 52;
            long uz = (packed << 26) >> 38;
            sum += ux ^ (uy << 8) ^ (uz << 16);
        }
        return sum;
    }

    public static void main(String[] args) {
        Timing.time("noise_2M", () -> (long) benchNoiseSample());
        Timing.time("octave_200K", () -> (long) benchOctaveNoise());
        Timing.time("binsearch_5M", () -> benchBinarySearch());
        Timing.time("distance_3M", () -> (long) benchDistanceField());
        Timing.time("blockpos_10M", () -> benchBlockPosPack());

        System.out.println("DONE");
    }
}
