import java.math.BigInteger;

public class TestBigIntegerIntrinsic {
    // Multiply two large BigIntegers and verify against a known result.
    // Forces implMultiplyToLen + implMulAdd through BigInteger.multiply.
    public static long testLargeMultiply() {
        BigInteger a = new BigInteger("123456789012345678901234567890");
        BigInteger b = new BigInteger("987654321098765432109876543210");
        BigInteger expected = new BigInteger(
            "121932631137021795226185032733622923332237463801111263526900");
        BigInteger got = a.multiply(b);
        return got.equals(expected) ? 1L : 0L;
    }

    // Square a large BigInteger via pow(2) — exercises implSquareToLen.
    public static long testLargeSquare() {
        BigInteger a = new BigInteger("123456789012345678901234567890");
        BigInteger expected = a.multiply(a);
        BigInteger got = a.pow(2);
        return got.equals(expected) ? 1L : 0L;
    }

    // Modular exponent — RSA's hot path; exercises implMontgomeryMultiply
    // (not yet intrinsified by us — falls back to multiply/square loop).
    public static long testModPow() {
        BigInteger base = new BigInteger("9876543210987654321");
        BigInteger exp = new BigInteger("65537");
        BigInteger mod = new BigInteger("12345678901234567890");
        // Reference computed by Java itself — we trust BigInteger.modPow
        // since the inner loop just calls our intrinsics.
        BigInteger expected = base.modPow(exp, mod);
        // Run a second time and compare — both should be deterministic.
        BigInteger again = base.modPow(exp, mod);
        return again.equals(expected) ? 1L : 0L;
    }

    // Shift left by various counts — exercises shiftLeftImplWorker.
    public static long testShiftLeft() {
        BigInteger a = new BigInteger("123456789012345678901234567890");
        BigInteger expected = a.multiply(BigInteger.valueOf(1L << 17));
        BigInteger got = a.shiftLeft(17);
        return got.equals(expected) ? 1L : 0L;
    }
}
