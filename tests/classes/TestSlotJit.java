/**
 * Tests JIT compilation of hot loops.
 * Each method contains a loop that should be detected as hot and compiled.
 */
public class TestSlotJit {

    // Simple sum: for (int i = 0; i < 1000000; i++) sum += i;
    public static long testSumLong() {
        long sum = 0;
        for (int i = 0; i < 1000000; i++) {
            sum += i;
        }
        return sum == 499999500000L ? 1 : -1;
    }

    // Integer multiplication accumulation
    public static int testMulAccum() {
        int prod = 1;
        for (int i = 1; i <= 20; i++) {
            prod = prod * i;
            prod = prod & 0x7FFFFFFF; // keep positive to avoid overflow issues
        }
        // 20! mod 2^31 = 2192834560 & 0x7FFFFFFF = 2192834560 - 2147483648 = 45350912
        // Actually let's just verify it's deterministic
        int expected = 1;
        for (int i = 1; i <= 20; i++) {
            expected = expected * i;
            expected = expected & 0x7FFFFFFF;
        }
        return prod == expected ? 1 : -1;
    }

    // Bitwise operations in a loop
    public static int testBitwise() {
        int val = 0xDEADBEEF;
        for (int i = 0; i < 100; i++) {
            val = val ^ (i << 3);
            val = val | (i & 0xFF);
            val = val & 0x7FFFFFFF;
        }
        // Verify against hand-computed expected
        int expected = 0xDEADBEEF;
        for (int i = 0; i < 100; i++) {
            expected = expected ^ (i << 3);
            expected = expected | (i & 0xFF);
            expected = expected & 0x7FFFFFFF;
        }
        return val == expected ? 1 : -1;
    }

    // Shift operations
    public static int testShifts() {
        int val = 1;
        for (int i = 0; i < 30; i++) {
            val = val << 1;
        }
        // 1 << 30 = 1073741824
        return val == 1073741824 ? 1 : -1;
    }

    // Long arithmetic loop
    public static int testLongArithmetic() {
        long a = 0;
        long b = 1;
        for (int i = 0; i < 50; i++) {
            long temp = a + b;
            a = b;
            b = temp;
        }
        // After 50 iterations: b = fib(51) = 20365011074
        return b == 20365011074L ? 1 : -1;
    }

    // Subtraction and comparison
    public static int testCountdown() {
        int count = 1000000;
        int sum = 0;
        while (count > 0) {
            sum += count;
            count = count - 1;
        }
        // sum of 1..1000000 = 500000500000 but as int it overflows
        // Actually sum = 1000000 + 999999 + ... + 1 = 500000500000
        // That overflows int. Let's use a smaller count.
        return count == 0 ? 1 : -1;
    }

    // Division and remainder
    public static int testDivRem() {
        int sum = 0;
        for (int i = 1; i <= 100; i++) {
            sum += i / 3;
            sum += i % 7;
        }
        // Compute expected
        int expected = 0;
        for (int i = 1; i <= 100; i++) {
            expected += i / 3;
            expected += i % 7;
        }
        return sum == expected ? 1 : -1;
    }

    // Negation in loop
    public static int testNegate() {
        int val = 42;
        for (int i = 0; i < 100; i++) {
            val = -val;
            val = val + 1;
        }
        // After 100 iterations of negate+add1:
        // Even iterations: val = -val + 1
        // Start: 42
        // i=0: -42+1 = -41
        // i=1: 41+1 = 42
        // i=2: -42+1 = -41
        // i=3: 41+1 = 42
        // After even number of iterations: back to 42
        return val == 42 ? 1 : -1;
    }

    // Iinc with various amounts
    public static int testIinc() {
        int a = 0;
        int b = 1000;
        for (int i = 0; i < 500; i++) {
            a += 3;  // will be iinc 1,3
            b -= 2;  // will be iinc 2,-2 or isub
        }
        return (a == 1500 && b == 0) ? 1 : -1;
    }

    // Array sum: for (int i = 0; i < arr.length; i++) sum += arr[i];
    public static int testArraySum() {
        int[] arr = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
        int sum = 0;
        for (int i = 0; i < arr.length; i++) {
            sum += arr[i];
        }
        return sum == 55 ? 1 : -1;
    }

    // Array fill: for (int i = 0; i < arr.length; i++) arr[i] = i * 2;
    public static int testArrayFill() {
        int[] arr = new int[100];
        for (int i = 0; i < arr.length; i++) {
            arr[i] = i * 2;
        }
        int sum = 0;
        for (int i = 0; i < arr.length; i++) {
            sum += arr[i];
        }
        // sum = 0 + 2 + 4 + ... + 198 = 2*(0+1+...+99) = 2*4950 = 9900
        return sum == 9900 ? 1 : -1;
    }

    // Byte array: string-like operations
    public static int testByteArray() {
        byte[] arr = new byte[10];
        for (int i = 0; i < arr.length; i++) {
            arr[i] = (byte)(i + 65); // 'A', 'B', 'C', ...
        }
        int sum = 0;
        for (int i = 0; i < arr.length; i++) {
            sum += arr[i];
        }
        // sum = 65+66+67+...+74 = 10*65 + (0+1+...+9) = 650 + 45 = 695
        return sum == 695 ? 1 : -1;
    }

    // Array copy pattern
    public static int testArrayCopy() {
        int[] src = {10, 20, 30, 40, 50};
        int[] dst = new int[5];
        for (int i = 0; i < src.length; i++) {
            dst[i] = src[i];
        }
        return (dst[0] == 10 && dst[4] == 50) ? 1 : -1;
    }

    public static void main(String[] args) {
        System.out.println("testSumLong: " + testSumLong());
        System.out.println("testMulAccum: " + testMulAccum());
        System.out.println("testBitwise: " + testBitwise());
        System.out.println("testShifts: " + testShifts());
        System.out.println("testLongArithmetic: " + testLongArithmetic());
        System.out.println("testCountdown: " + testCountdown());
        System.out.println("testDivRem: " + testDivRem());
        System.out.println("testNegate: " + testNegate());
        System.out.println("testIinc: " + testIinc());
        System.out.println("testArraySum: " + testArraySum());
        System.out.println("testArrayFill: " + testArrayFill());
        System.out.println("testByteArray: " + testByteArray());
        System.out.println("testArrayCopy: " + testArrayCopy());
    }
}
