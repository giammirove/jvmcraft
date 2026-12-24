/**
 * Reproduce CharacterData00 clinit failure.
 * The class decompresses Unicode tables from String constants using toCharArray().
 */
public class TestSlotCharData {

    // Test 1: Does Character work for ASCII?
    public static int testCharacterDataInit() {
        try {
            int type = Character.getType('A');
            if (type != Character.UPPERCASE_LETTER) return -1;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 1b: Does Character work for CJK (triggers CharacterData00)?
    public static int testCharacterDataCJK() {
        try {
            int type = Character.getType(0x4E00); // CJK UNIFIED IDEOGRAPH
            if (type == 0) return -1; // should be OTHER_LETTER (5)
            return 1;
        } catch (Throwable t) {
            return -(500 + t.getClass().getName().length());
        }
    }

    // Test 2: String.toCharArray on Latin1 string
    public static int testToCharArrayLatin1() {
        String s = "Hello";
        char[] arr = s.toCharArray();
        if (arr.length != 5) return -1;
        if (arr[0] != 'H') return -2;
        return 1;
    }

    // Test 3: String with special chars (like CharacterData00 uses)
    public static int testToCharArraySpecial() {
        // CharacterData00 stores data as strings with chars 0x0000-0xFFFF
        char[] data = {0x0001, 0x0002, 0x4E00, 0xFFFF};
        String s = new String(data);
        char[] arr = s.toCharArray();
        if (arr.length != 4) return -1;
        if (arr[0] != 0x0001) return -2;
        if (arr[2] != 0x4E00) return -(300 + (int)arr[2]); // show what we actually got
        if (arr[3] != 0xFFFF) return -4;
        return 1;
    }

    // Test 3b: isolate — just one char > 0xFF
    public static int testSingleUtf16Char() {
        char[] data = {'A', (char)0x4E00};
        String s = new String(data);
        if (s.length() != 2) return -(100 + s.length());
        char c = s.charAt(1);
        if (c != 0x4E00) return -(200 + (int)c);
        return 1;
    }

    // Test 3c: charAt on UTF-16 string
    public static int testCharAtUtf16() {
        String s = "一丁丂";
        if (s.length() != 3) return -(100 + s.length());
        if (s.charAt(0) != 0x4E00) return -(200 + (int)s.charAt(0));
        if (s.charAt(1) != 0x4E01) return -(300 + (int)s.charAt(1));
        return 1;
    }

    // Test 4: String.length on strings with null chars
    public static int testLengthWithNulls() {
        char[] data = {0, 0, 0, 0, 0};
        String s = new String(data);
        if (s.length() != 5) return -1;
        char[] back = s.toCharArray();
        if (back.length != 5) return -2;
        return 1;
    }

    // Test 5: Direct CharacterData00 test via Character methods
    public static int testCharacterMethods() {
        try {
            if (!Character.isLetter('a')) return -1;
            if (!Character.isDigit('5')) return -2;
            if (!Character.isWhitespace(' ')) return -3;
            if (Character.toLowerCase('A') != 'a') return -4;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 6: CharacterData00 directly — the actual failing path
    public static int testCharacterData00Direct() {
        try {
            // This is what CharacterData00.of(int) does
            // It accesses static final String fields that contain compressed tables
            Class<?> cd = Class.forName("java.lang.CharacterData00");
            java.lang.reflect.Field f = cd.getDeclaredField("A");
            f.setAccessible(true);
            String a = (String) f.get(null);
            if (a == null) return -1;
            if (a.length() == 0) return -2;
            char[] arr = a.toCharArray();
            if (arr.length == 0) return -3;
            return 1;
        } catch (Throwable t) {
            // If CharacterData00 fails to init, we get ExceptionInInitializerError
            return -(1000 + t.getClass().getName().length());
        }
    }

    public static void main(String[] args) {
        System.out.println("testCharacterDataCJK: " + testCharacterDataCJK());
        System.out.println("testToCharArrayLatin1: " + testToCharArrayLatin1());
        System.out.println("testSingleUtf16Char: " + testSingleUtf16Char());
        System.out.println("testCharAtUtf16: " + testCharAtUtf16());
        System.out.println("testToCharArraySpecial: " + testToCharArraySpecial());
        System.out.println("testLengthWithNulls: " + testLengthWithNulls());
        System.out.println("testCharacterDataInit: " + testCharacterDataInit());
        System.out.println("testCharacterMethods: " + testCharacterMethods());
        System.out.println("testCharacterData00Direct: " + testCharacterData00Direct());
    }
}
