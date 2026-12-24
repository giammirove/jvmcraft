import java.util.Arrays;

/** Equality and hashes of arrays of all short lengths, which compiled code computes with vectors. */
public class TestArrayLoops {
    static final int LONGEST = 150;

    static int slowHash(int result, int[] values, int from, int to) {
        for (int i = from; i < to; i++) result = 31 * result + values[i];
        return result;
    }

    static boolean equal(byte[] a, byte[] b) { return Arrays.equals(a, b); }
    static boolean equal(char[] a, char[] b) { return Arrays.equals(a, b); }
    static boolean equal(String a, String b) { return a.equals(b); }

    static int equality(int length, String characters) {
        char[] text = new char[length];
        for (int i = 0; i < length; i++) text[i] = characters.charAt(i % characters.length());
        String s = new String(text), same = new String(text);
        byte[] bytes = new byte[length];
        for (int i = 0; i < length; i++) bytes[i] = (byte) text[i];
        int wrong = 0;
        if (!equal(s, same) || !equal(text, text.clone()) || !equal(bytes, bytes.clone()) || !equal(text, text)) wrong++;
        for (int i = 0; i < length; i++) {
            char[] other = text.clone();
            other[i] ^= 1;
            byte[] otherBytes = bytes.clone();
            otherBytes[i] ^= (byte) 0x80;
            if (equal(s, new String(other)) || equal(text, other) || equal(bytes, otherBytes)) wrong++;
        }
        if (length > 0 && (equal(s, s.substring(1)) || equal(text, Arrays.copyOf(text, length - 1)) || equal(bytes, Arrays.copyOf(bytes, length + 1)))) wrong++;
        if (equal(bytes, null) || equal(null, bytes) || !equal((byte[]) null, null) || equal(text, null) || equal(null, text)) wrong++;
        return wrong;
    }

    static int hashes(int length, int seed) {
        int[] values = new int[length];
        byte[] bytes = new byte[length];
        short[] shorts = new short[length];
        char[] chars = new char[length], latin = new char[length];
        int[] asBytes = new int[length], asShorts = new int[length], asChars = new int[length], asLatin = new int[length];
        for (int i = 0; i < length; i++) {
            seed = seed * 1103515245 + 12345;
            values[i] = seed;
            asBytes[i] = bytes[i] = (byte) (seed >> 16);
            asShorts[i] = shorts[i] = (short) (seed >> 16);
            asChars[i] = chars[i] = (char) (seed >> 16);
            asLatin[i] = latin[i] = (char) (seed >> 16 & 0xff);
        }
        int wrong = 0;
        if (Arrays.hashCode(values) != slowHash(1, values, 0, length)) wrong++;
        if (Arrays.hashCode(bytes) != slowHash(1, asBytes, 0, length)) wrong++;
        if (Arrays.hashCode(shorts) != slowHash(1, asShorts, 0, length)) wrong++;
        if (Arrays.hashCode(chars) != slowHash(1, asChars, 0, length)) wrong++;
        if (new String(chars).hashCode() != slowHash(0, asChars, 0, length)) wrong++;
        if (new String(latin).hashCode() != slowHash(0, asLatin, 0, length)) wrong++;
        return wrong;
    }

    /** What is stored before and behind them isn't seen too early or too late. */
    static int order(byte[] a, byte[] b, int at) {
        a[at] = 1;
        boolean first = Arrays.equals(a, b);
        b[at] = 1;
        boolean second = Arrays.equals(a, b);
        a[at] = 2;
        int hash = Arrays.hashCode(a);
        a[at] = 0;
        b[at] = 0;
        return (first ? 100 : 0) + (second ? 10 : 0) + hash % 10 + (Arrays.equals(a, b) ? 1000 : 0);
    }

    public static void main(String[] args) {
        int wrong = 0;
        long orders = 0;
        for (int round = 0; round < 40; round++) {
            for (int length = 0; length < LONGEST; length++) {
                wrong += equality(length, "abcdefghij\u00e9") + equality(length, "x\u4e2dy\u6587") + hashes(length, round * 1000 + length);
                if (length > 0) orders = orders * 7 + order(new byte[length], new byte[length], round % length);
            }
            if (round % 20 == 0) System.out.println(round + ": " + wrong + " " + orders);
        }
        System.out.println("wrong: " + wrong + ", " + orders);
        try {
            System.out.println(equal((String) null, "a"));
        } catch (NullPointerException e) {
            System.out.println("no string");
        }
    }
}
