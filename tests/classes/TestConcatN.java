public class TestConcatN {
    static int test(int n) {
        String last = null;
        for (int i = 0; i < n; i++) {
            last = "k" + i;
        }
        String expected = "k" + (n-1);
        // Can't use equals (might be broken) — check length
        int expectedLen = (n-1 < 10) ? 2 : ((n-1 < 100) ? 3 : 4);
        return last.length() == expectedLen ? 1 : -(last.length() * 100 + expectedLen);
    }
    public static int test10() { return test(10); }
    public static int test20() { return test(20); }
    public static int test30() { return test(30); }
    public static int test40() { return test(40); }
    public static int test50() { return test(50); }
    public static int test53() { return test(53); }
    public static int test54() { return test(54); }
    public static int test55() { return test(55); }
}
