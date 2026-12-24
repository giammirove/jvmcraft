public class BenchSum {
    static long sum() {
        long sum = 0;
        for (int i = 0; i < 1000000000; i++) sum += i;
        return sum;
    }

    public static void main(String[] args) {
        Timing.time("sum_1B", () -> sum());
    }
}
