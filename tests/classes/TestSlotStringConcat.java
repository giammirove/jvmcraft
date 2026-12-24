import java.lang.invoke.*;

/**
 * Tests StringConcatFactory (makeConcatWithConstants) — the invokedynamic bootstrap
 * that handles string concatenation in modern Java.
 */
public class TestSlotStringConcat {

    // Basic string + string
    public static int testConcatStrings() {
        try {
            String a = "Hello";
            String b = " World";
            String r = a + b;
            return "Hello World".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatStrings: " + t); return -99; }
    }

    // String + int
    public static int testConcatStringInt() {
        try {
            String s = "value=";
            int n = 42;
            String r = s + n;
            return "value=42".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatStringInt: " + t); return -99; }
    }

    // Multiple types: String + int + boolean + char
    public static int testConcatMultiType() {
        try {
            String r = "x=" + 10 + ",b=" + true + ",c=" + 'Z';
            return "x=10,b=true,c=Z".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatMultiType: " + t); return -99; }
    }

    // String + long + double
    public static int testConcatLongDouble() {
        try {
            long l = 123456789L;
            double d = 3.14;
            String r = "l=" + l + ",d=" + d;
            return ("l=123456789,d=3.14".equals(r)) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatLongDouble: " + t); return -99; }
    }

    // Concat with null reference
    public static int testConcatNull() {
        try {
            String s = null;
            String r = "val=" + s;
            return "val=null".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatNull: " + t); return -99; }
    }

    // Concat in a loop (exercises repeated invokedynamic site)
    public static int testConcatLoop() {
        try {
            String result = "";
            for (int i = 0; i < 5; i++) {
                result = result + i;
            }
            return "01234".equals(result) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcatLoop: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testConcatStrings: " + testConcatStrings());
        System.out.println("testConcatStringInt: " + testConcatStringInt());
        System.out.println("testConcatMultiType: " + testConcatMultiType());
        System.out.println("testConcatLongDouble: " + testConcatLongDouble());
        System.out.println("testConcatNull: " + testConcatNull());
        System.out.println("testConcatLoop: " + testConcatLoop());
    }
}
