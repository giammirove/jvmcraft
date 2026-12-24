public class TestConcatTrace {
    // Minimal: create "k"+54 via invokedynamic and check its length
    public static int testSingle54() {
        String s = "k" + 54;
        return s.length() == 3 ? 1 : -s.length();
    }
    // Create "k"+0 then "k"+54 — does the first affect the second?
    public static int testSequential() {
        String a = "k" + 0;
        String b = "k" + 54;
        return (a.length() == 2 && b.length() == 3) ? 1 : -(a.length()*10 + b.length());
    }
    // Create 54 strings then check the 55th
    public static int testAfter54() {
        for (int i = 0; i < 54; i++) {
            String s = "k" + i;
        }
        String s54 = "k" + 54;
        return s54.length() == 3 ? 1 : -s54.length();
    }
}
