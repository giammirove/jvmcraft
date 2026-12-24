/**
 * JIT tests for patterns found in real-world code (HashMap, rehash, etc.)
 * These test object array access, null checks, and more complex loop shapes.
 */
public class TestSlotJit2 {

    // Object array scan: find first non-null (rehash pattern)
    public static int testObjectArrayScan() {
        Object[] arr = new Object[100];
        arr[50] = "hello";
        arr[75] = "world";
        int count = 0;
        for (int i = 0; i < arr.length; i++) {
            if (arr[i] != null) {
                count++;
            }
        }
        return count == 2 ? 1 : -1;
    }

    // Backward scan: iterate from end to find non-null (rehash uses this)
    public static int testBackwardScan() {
        Object[] arr = new Object[100];
        arr[10] = "found";
        int idx = arr.length - 1;
        while (idx >= 0) {
            if (arr[idx] != null) {
                break;
            }
            idx--;
        }
        return idx == 10 ? 1 : -1;
    }

    // Object array copy with null check (like rehash moving entries)
    public static int testObjectArrayCopyNonNull() {
        Object[] src = new Object[20];
        Object[] dst = new Object[20];
        src[3] = "a";
        src[7] = "b";
        src[15] = "c";
        int moved = 0;
        for (int i = 0; i < src.length; i++) {
            if (src[i] != null) {
                dst[i] = src[i];
                moved++;
            }
        }
        return (moved == 3 && dst[3] != null && dst[7] != null && dst[15] != null) ? 1 : -1;
    }

    // int[] with conditional (like hash table probing)
    public static int testLinearProbe() {
        int[] table = new int[32];
        table[5] = 42;
        table[6] = 99;
        table[7] = 0;  // empty slot
        int start = 5;
        int idx = start;
        int count = 0;
        while (table[idx] != 0) {
            count++;
            idx = (idx + 1) & 31;
            if (idx == start) break;
        }
        return (count == 2 && idx == 7) ? 1 : -1;
    }

    // Nested counting: outer loop with inner scan
    public static int testNestedCount() {
        int[] arr = {1, 0, 3, 0, 5, 0, 7, 0, 9, 0};
        int totalNonZero = 0;
        for (int pass = 0; pass < 3; pass++) {
            for (int i = 0; i < arr.length; i++) {
                if (arr[i] != 0) {
                    totalNonZero++;
                }
            }
        }
        return totalNonZero == 15 ? 1 : -1;
    }

    // Array store with computed index (like rehash with & mask)
    public static int testMaskedStore() {
        int[] table = new int[16];
        for (int i = 0; i < 100; i++) {
            int idx = i & 15;
            table[idx] = table[idx] + 1;
        }
        // Each slot gets floor(100/16)=6 or 7 hits
        int sum = 0;
        for (int i = 0; i < 16; i++) {
            sum += table[i];
        }
        return sum == 100 ? 1 : -1;
    }

    // Long array: sum of long values
    public static int testLongArraySum() {
        long[] arr = new long[50];
        for (int i = 0; i < arr.length; i++) {
            arr[i] = (long)i * 1000000L;
        }
        long sum = 0;
        for (int i = 0; i < arr.length; i++) {
            sum += arr[i];
        }
        // sum = 1000000 * (0+1+...+49) = 1000000 * 1225 = 1225000000
        return sum == 1225000000L ? 1 : -1;
    }

    // while loop with multiple exit conditions
    public static int testMultiExit() {
        int[] data = new int[1000];
        data[500] = -1;  // sentinel
        for (int i = 0; i < 1000; i++) {
            data[i] = i;
        }
        data[500] = -1;
        int i = 0;
        int sum = 0;
        while (i < data.length && data[i] >= 0) {
            sum += data[i];
            i++;
        }
        // sum = 0+1+2+...+499 = 124750
        return (i == 500 && sum == 124750) ? 1 : -1;
    }

    // Char/short array iteration (like String operations)
    public static int testCharArrayHash() {
        char[] chars = {'H', 'e', 'l', 'l', 'o'};
        int hash = 0;
        for (int i = 0; i < chars.length; i++) {
            hash = hash * 31 + chars[i];
        }
        // Same as "Hello".hashCode()
        int expected = 0;
        expected = expected * 31 + 'H';
        expected = expected * 31 + 'e';
        expected = expected * 31 + 'l';
        expected = expected * 31 + 'l';
        expected = expected * 31 + 'o';
        return hash == expected ? 1 : -1;
    }

    // Comparison-heavy: find min/max
    public static int testMinMax() {
        int[] arr = {5, 3, 8, 1, 9, 2, 7, 4, 6, 0};
        int min = arr[0];
        int max = arr[0];
        for (int i = 1; i < arr.length; i++) {
            if (arr[i] < min) min = arr[i];
            if (arr[i] > max) max = arr[i];
        }
        return (min == 0 && max == 9) ? 1 : -1;
    }

    // Rehash pattern: iterate objects, call hashCode, probe new table
    public static int testRehash() {
        Object[] keys = new Object[32];
        int[] values = new int[32];
        keys[3] = "alpha";
        keys[10] = "beta";
        keys[20] = "gamma";
        keys[28] = "delta";
        values[3] = 1;
        values[10] = 2;
        values[20] = 3;
        values[28] = 4;

        Object[] newKeys = new Object[64];
        int[] newValues = new int[64];
        int mask = 63;

        int n = keys.length;
        int count = 4; // realSize
        while (count > 0) {
            n--;
            while (keys[n] == null) {
                n--;
            }
            int idx = keys[n].hashCode() & mask;
            while (newKeys[idx] != null) {
                idx = (idx + 1) & mask;
            }
            newKeys[idx] = keys[n];
            newValues[idx] = values[n];
            count--;
        }

        // Verify all 4 entries were moved
        int found = 0;
        for (int i = 0; i < newKeys.length; i++) {
            if (newKeys[i] != null) found++;
        }
        return found == 4 ? 1 : -1;
    }

    // Loop with getfield (object field access inside loop)
    public static int testFieldAccessLoop() {
        int[] arr = new int[100];
        for (int i = 0; i < arr.length; i++) {
            arr[i] = i;
        }
        // Sum using array.length access each iteration (getfield on array)
        int sum = 0;
        int len = arr.length;
        for (int i = 0; i < len; i++) {
            sum += arr[i];
        }
        return sum == 4950 ? 1 : -1;
    }

    // Loop with method call (invokestatic inside loop body)
    public static int testLoopWithMethodCall() {
        int sum = 0;
        for (int i = 0; i < 100; i++) {
            sum += Math.abs(i - 50);
        }
        // sum of |i-50| for i=0..99: (50+49+...+1) + (0+1+...+49) = 1275+1225 = 2500
        return sum == 2500 ? 1 : -1;
    }

    // Double-nested with object array (like rehash outer+inner)
    public static int testDoubleNestedObjectArray() {
        Object[] table = new Object[16];
        table[2] = "a";
        table[5] = "b";
        table[9] = "c";

        // Count non-null then reverse-scan
        int count = 0;
        for (int i = 0; i < table.length; i++) {
            if (table[i] != null) count++;
        }

        Object[] result = new Object[count];
        int idx = 0;
        for (int i = table.length - 1; i >= 0; i--) {
            if (table[i] != null) {
                result[idx++] = table[i];
            }
        }
        return (count == 3 && idx == 3) ? 1 : -1;
    }

    public static void main(String[] args) {
        System.out.println("testObjectArrayScan: " + testObjectArrayScan());
        System.out.println("testBackwardScan: " + testBackwardScan());
        System.out.println("testObjectArrayCopyNonNull: " + testObjectArrayCopyNonNull());
        System.out.println("testLinearProbe: " + testLinearProbe());
        System.out.println("testNestedCount: " + testNestedCount());
        System.out.println("testMaskedStore: " + testMaskedStore());
        System.out.println("testLongArraySum: " + testLongArraySum());
        System.out.println("testMultiExit: " + testMultiExit());
        System.out.println("testCharArrayHash: " + testCharArrayHash());
        System.out.println("testMinMax: " + testMinMax());
        System.out.println("testRehash: " + testRehash());
        System.out.println("testFieldAccessLoop: " + testFieldAccessLoop());
        System.out.println("testLoopWithMethodCall: " + testLoopWithMethodCall());
        System.out.println("testDoubleNestedObjectArray: " + testDoubleNestedObjectArray());
    }
}
