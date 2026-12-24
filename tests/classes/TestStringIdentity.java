public class TestStringIdentity {
    // Check if strings created in loop share the same byte[] value
    public static int testValueIdentity() {
        String[] strs = new String[100];
        for (int i = 0; i < 100; i++) {
            strs[i] = "k" + i;
        }
        // Use System.identityHashCode on the value arrays to check sharing
        // Actually we can't access private field, but we can check a proxy:
        // If two strings share the same char data, modifying one would affect the other.
        // But strings are immutable... Let's check via a different approach.
        // Check length: if k0 and k54 truly share data, one will have wrong length
        int len0 = strs[0].length();
        int len54 = strs[54].length();
        if (len0 != 2) return -(100 + len0); // k0 should be 2
        if (len54 != 3) return -(200 + len54); // k54 should be 3
        // Check actual chars
        if (strs[0].charAt(0) != 'k') return -301;
        if (strs[0].charAt(1) != '0') return -(400 + (int)strs[0].charAt(1));
        if (strs[54].charAt(0) != 'k') return -501;
        if (strs[54].charAt(1) != '5') return -(600 + (int)strs[54].charAt(1));
        if (strs[54].charAt(2) != '4') return -(700 + (int)strs[54].charAt(2));
        return 1;
    }
}
