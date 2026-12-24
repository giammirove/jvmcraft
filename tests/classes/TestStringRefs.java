public class TestStringRefs {
    // Use System.identityHashCode as a proxy for the internal heap ref
    public static int testIdentityHashes() {
        String[] strs = new String[55];
        for (int i = 0; i < 55; i++) {
            strs[i] = "k" + i;
        }
        // Check if strs[0] and strs[54] have same identity (same object!)
        if (strs[0] == strs[54]) return -1; // same reference!
        // Check if they have same identityHashCode (strong hint of same object)
        if (System.identityHashCode(strs[0]) == System.identityHashCode(strs[54])) return -2;
        return 1;
    }
}
