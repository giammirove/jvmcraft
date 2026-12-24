public class TestStringLoop {
    // Create strings in a loop and check they're all unique
    public static int testLoopStringsUnique() {
        String[] strs = new String[100];
        for (int i = 0; i < 100; i++) {
            strs[i] = "k" + i;
        }
        // Check all pairs are not equal
        for (int i = 0; i < 100; i++) {
            for (int j = i + 1; j < 100; j++) {
                if (strs[i].equals(strs[j])) {
                    return -(i * 1000 + j);
                }
            }
        }
        return 1;
    }
    // Check hashCodes in loop context
    public static int testLoopHashCodes() {
        String[] strs = new String[100];
        for (int i = 0; i < 100; i++) {
            strs[i] = "k" + i;
        }
        for (int i = 0; i < 100; i++) {
            for (int j = i + 1; j < 100; j++) {
                if (strs[i].hashCode() == strs[j].hashCode()) {
                    return -(i * 1000 + j);
                }
            }
        }
        return 1;
    }
}
