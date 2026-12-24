import jnt.scimark2.*;

/**
 * The 5 kernels of SciMark 2.0 at their default sizes (Constants), set up as
 * jnt.scimark2.kernel does, but each with a fixed number of cycles instead of a
 * minimum time. The results are checked: FFT and LU by their residual as kernel
 * does, the others by their bits (Java's floating point is exact).
 */
public class BenchSciMark {
    interface Kernel { boolean run() throws Exception; }
    static long t0, t1;

    static void run(String name, Kernel k) {
        Timing.timePart(name, () -> {
            if (!k.run()) throw new IllegalStateException("wrong result");
            return t1 - t0;
        });
    }

    static double[] vector(int n, Random r) {
        double[] a = new double[n];
        for (int i = 0; i < n; i++) a[i] = r.nextDouble();
        return a;
    }
    static double[][] matrix(int n, Random r) {
        double[][] a = new double[n][];
        for (int i = 0; i < n; i++) a[i] = vector(n, r);
        return a;
    }
    static boolean same(String name, double[][] result, long expected) {
        long h = 0;
        for (double[] row : result) for (double v : row) h = h * 31 + Double.doubleToRawLongBits(v);
        if (h != expected) System.out.println(name + " digest " + h + "L");
        return h == expected;
    }

    static boolean fft(int cycles) {
        int n = Constants.FFT_SIZE;
        double[] x = vector(2 * n, new Random(Constants.RANDOM_SEED));
        t0 = System.nanoTime();
        for (int i = 0; i < cycles; i++) { FFT.transform(x); FFT.inverse(x); }
        t1 = System.nanoTime();
        return FFT.test(x) / n <= 1.0e-10;
    }

    static boolean sor(int cycles) {
        double[][] g = matrix(Constants.SOR_SIZE, new Random(Constants.RANDOM_SEED));
        t0 = System.nanoTime();
        SOR.execute(1.25, g, cycles);
        t1 = System.nanoTime();
        return same("SOR", g, 3491040236566380867L);
    }

    static boolean monteCarlo(int samples) {
        t0 = System.nanoTime();
        double pi = MonteCarlo.integrate(samples);
        t1 = System.nanoTime();
        return same("MonteCarlo", new double[][] {{pi}}, 4614254683790398436L);
    }

    static boolean sparse(int cycles) {
        int n = Constants.SPARSE_SIZE_M, nr = Constants.SPARSE_SIZE_nz / n, anz = nr * n;
        Random r = new Random(Constants.RANDOM_SEED);
        double[] x = vector(n, r), y = new double[n], val = vector(anz, r);
        int[] col = new int[anz], row = new int[n + 1];
        for (int i = 0; i < n; i++) {
            row[i + 1] = row[i] + nr;
            int step = Math.max(i / nr, 1);
            for (int k = 0; k < nr; k++) col[row[i] + k] = k * step;
        }
        t0 = System.nanoTime();
        SparseCompRow.matmult(y, val, row, col, x, cycles);
        t1 = System.nanoTime();
        return same("SparseMatMult", new double[][] {y}, -1990663367624527563L);
    }

    static boolean lu(int cycles) {
        int n = Constants.LU_SIZE;
        Random r = new Random(Constants.RANDOM_SEED);
        double[][] a = matrix(n, r), lu = new double[n][n];
        int[] pivot = new int[n];
        t0 = System.nanoTime();
        for (int c = 0; c < cycles; c++) {
            for (int i = 0; i < n; i++) for (int j = 0; j < n; j++) lu[i][j] = a[i][j];
            LU.factor(lu, pivot);
        }
        t1 = System.nanoTime();
        double[] b = vector(n, r), x = b.clone();
        LU.solve(lu, pivot, x);
        double norm = 0;
        for (int i = 0; i < n; i++) {
            double sum = 0;
            for (int j = 0; j < n; j++) sum += a[i][j] * x[j];
            norm += Math.abs(b[i] - sum);
        }
        return norm / n <= 1.0e-12;
    }

    public static void main(String[] args) {
        run("FFT", () -> fft(500));
        run("SOR", () -> sor(1500));
        run("MonteCarlo", () -> monteCarlo(3500000));
        run("SparseMatMult", () -> sparse(5000));
        run("LU", () -> lu(90));
    }
}
