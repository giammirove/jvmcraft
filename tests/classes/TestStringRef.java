public class TestStringRef {
    // Return the identity hash of strs[0] and strs[54]'s value arrays
    // If they're the same object, identityHashCode will match
    public static int testValueArraySharing() {
        String[] strs = new String[55];
        for (int i = 0; i < 55; i++) {
            strs[i] = "k" + i;
        }
        // Use reflection-free trick: get the value field via Unsafe or just
        // compare identity. Actually in JDK9+ we can't access value directly.
        // But we CAN test: if they share the array, charAt will show it.
        // strs[0] should be "k0" (len 2), strs[54] should be "k54" (len 3)
        // If strs[54] shares strs[0]'s array, strs[54].charAt(0)='k', charAt(1)='0'
        char c0 = strs[54].charAt(0);
        char c1 = strs[54].charAt(1);
        // Return chars as encoded int
        return c0 * 256 + c1; // Expected: 'k'*256+'5' = 107*256+53 = 27445
        // If sharing strs[0]: 'k'*256+'0' = 107*256+48 = 27440
    }

    // Check ALL strings for corruption after loop
    public static int testFindFirstCorrupt() {
        String[] strs = new String[55];
        for (int i = 0; i < 55; i++) {
            strs[i] = "k" + i;
        }
        for (int i = 0; i < 55; i++) {
            String expected = "k" + i;
            // Can't use equals (it's broken for this case!)
            // Check length first
            if (strs[i].length() != expected.length()) {
                return -(i * 10 + 1); // length mismatch at index i
            }
            // Check char by char
            for (int c = 0; c < strs[i].length(); c++) {
                if (strs[i].charAt(c) != expected.charAt(c)) {
                    return -(i * 10 + 2); // char mismatch at index i
                }
            }
        }
        return 1;
    }

    // Simpler: check each string right after creation (before corruption can happen)
    public static int testCheckImmediately() {
        for (int i = 0; i < 55; i++) {
            String s = "k" + i;
            String expected;
            if (i < 10) expected = "k" + (char)('0' + i);
            else expected = "k" + (char)('0' + i/10) + (char)('0' + i%10);
            // Check length
            int expectedLen = (i < 10) ? 2 : 3;
            if (s.length() != expectedLen) {
                return -(i * 10 + 1); // wrong length at i
            }
        }
        return 1;
    }
}
