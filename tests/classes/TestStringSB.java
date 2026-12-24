public class TestStringSB {
    // Force StringBuilder usage (avoid StringConcatFactory)
    public static int testWithStringBuilder() {
        String[] strs = new String[55];
        for (int i = 0; i < 55; i++) {
            StringBuilder sb = new StringBuilder();
            sb.append("k");
            sb.append(i);
            strs[i] = sb.toString();
        }
        int len0 = strs[0].length();
        int len54 = strs[54].length();
        return (len0 == 2 && len54 == 3) ? 1 : -(len0 * 10 + len54);
    }
}
