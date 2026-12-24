public class TestStringK0K54 {
    public static int testLengths() {
        String a = "k0";
        String b = "k54";
        // a.length should be 2, b.length should be 3
        if (a.length() != 2) return -(a.length() * 100 + 1); // error code: actual_len*100 + 1
        if (b.length() != 3) return -(b.length() * 100 + 2); // error code: actual_len*100 + 2
        return 1;
    }
    public static int testCoder() {
        String a = "k0";
        String b = "k54";
        // Both should be LATIN1 (coder = 0)
        // Access via reflection or just check charAt
        if (a.charAt(0) != 'k') return -1;
        if (a.charAt(1) != '0') return -2;
        if (b.charAt(0) != 'k') return -3;
        if (b.charAt(1) != '5') return -4;
        if (b.charAt(2) != '4') return -5;
        return 1;
    }
    public static int testDirectEquals() {
        String a = "k0";
        String b = "k54";
        return a.equals(b) ? -1 : 1;
    }
    public static int testConcatEquals() {
        String a = "k" + 0;
        String b = "k" + 54;
        // These are dynamically created, not interned
        return a.equals(b) ? -1 : 1;
    }
}
