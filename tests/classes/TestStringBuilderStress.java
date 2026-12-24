/**
 * Stress test for StringBuilder operations that exercise:
 * - StringBuilder.toString() → Arrays.copyOfRange(value, 0, count)
 * - StringBuilder.append() → internal value[] resize
 * - Multiple iterations to trigger any field resolution cache bugs
 */
public class TestStringBuilderStress {

    // Test 1: basic toString correctness
    public static int testToString() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            StringBuilder sb = new StringBuilder();
            sb.append("hello");
            sb.append(i);
            String s = sb.toString();
            if (s == null || !s.startsWith("hello")) failures++;
            if (s.length() < 6) failures++;
        }
        return failures;
    }

    // Test 2: toString after many appends (triggers resize)
    public static int testResizeAndToString() {
        int failures = 0;
        for (int i = 0; i < 100; i++) {
            StringBuilder sb = new StringBuilder(4); // small initial capacity
            for (int j = 0; j < 50; j++) {
                sb.append("x");
            }
            String s = sb.toString();
            if (s.length() != 50) failures++;
        }
        return failures;
    }

    // Test 3: Arrays.copyOfRange directly on byte[]
    public static int testCopyOfRange() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            byte[] src = new byte[]{1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
            byte[] dst = java.util.Arrays.copyOfRange(src, 2, 7);
            if (dst.length != 5) failures++;
            if (dst[0] != 3 || dst[4] != 7) failures++;
        }
        return failures;
    }

    // Test 4: StringBuilder field access pattern (value field should be byte[])
    public static int testFieldAccess() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            StringBuilder sb = new StringBuilder("prefix");
            sb.append(i);
            String result = sb.toString();
            String expected = "prefix" + i;
            if (!result.equals(expected)) {
                failures++;
            }
        }
        return failures;
    }

    // Test 5: interleaved StringBuilder and String operations
    public static int testInterleaved() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            String a = "k" + i;
            StringBuilder sb = new StringBuilder();
            sb.append(a);
            sb.append("_suffix");
            String result = sb.toString();
            if (!result.equals(a + "_suffix")) failures++;
        }
        return failures;
    }
}
