/**
 * True getfield/putfield benchmark — real instance fields (NOT arrays).
 * Inner loop is: this.a = this.a + this.b  (2 getfield + 1 putfield per iter)
 * plus the loop's getfield on the counter holder.
 *   HotSpot: java -Xint BenchField
 *   JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchField
 */
public class BenchField {
    int a;
    int b;

    long run(int iters) {
        this.a = 0;
        this.b = 1;
        for (int i = 0; i < iters; i++) {
            this.a = this.a + this.b;   // getfield a, getfield b, putfield a
            this.b = this.a - this.b;   // getfield a, getfield b, putfield b
        }
        return (long) this.a + (long) this.b;
    }

    public static void main(String[] args) {
        BenchField f = new BenchField();
        Timing.time("field_20M", () -> f.run(20_000_000));
    }
}
