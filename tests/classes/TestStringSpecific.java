public class TestStringSpecific {
    // Create strs[0] and strs[54] in a loop, check lengths
    public static int testSpecificIndices() {
        String[] strs = new String[55];
        for (int i = 0; i < 55; i++) {
            strs[i] = "k" + i;
        }
        int len0 = strs[0].length();
        int len54 = strs[54].length();
        // Return encoded: len0 * 10 + len54
        return len0 * 10 + len54;
    }
    // Only create indices 0 and 54, skip others
    public static int testOnlyTwoStrings() {
        String a = "k" + 0;
        String b = "k" + 54;
        return a.length() * 10 + b.length(); // should be 2*10+3 = 23
    }
}
