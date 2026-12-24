/**
 * Tests StringConcatFactory with long strings (>47 chars) to exercise
 * the mix/prepend buffer allocation path.
 */
public class TestSlotStringConcatLong {

    // Object with a long toString result
    static class LongToString {
        private String value;
        LongToString(String v) { this.value = v; }
        public String toString() { return value; }
    }

    // Test: concat with an object whose toString() > 47 chars
    public static int testConcatLongObject() {
        try {
            // Create a string longer than typical buffer (>47 chars)
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 20; i++) sb.append("abcdefg");
            String longStr = sb.toString(); // 140 chars

            LongToString obj = new LongToString(longStr);
            String result = "prefix[" + obj + "]suffix";
            String expected = "prefix[" + longStr + "]suffix";
            return expected.equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testConcatLongObject: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    // Test: concat with two objects whose toString()s are long
    public static int testConcatTwoLongObjects() {
        try {
            StringBuilder sb1 = new StringBuilder();
            for (int i = 0; i < 20; i++) sb1.append("ABCDEFG");
            StringBuilder sb2 = new StringBuilder();
            for (int i = 0; i < 10; i++) sb2.append("1234567890");

            LongToString obj1 = new LongToString(sb1.toString()); // 140 chars
            LongToString obj2 = new LongToString(sb2.toString()); // 100 chars

            String result = "first=" + obj1 + ", second=" + obj2 + "]";
            String expected = "first=" + sb1.toString() + ", second=" + sb2.toString() + "]";
            return expected.equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testConcatTwoLongObjects: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    // Test: record-like toString via ObjectMethods pattern
    public static int testConcatRecordToString() {
        try {
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 25; i++) sb.append("xyz_");
            String longStr = sb.toString(); // 100 chars

            // Simulate ObjectMethods.toString pattern: "ClassName[field=value]"
            Object fieldValue = new LongToString(longStr);
            String className = "MyRecord";
            // This exercises the same concat path: prefix + Object.toString() + suffix
            String result = className + "[value=" + fieldValue + "]";
            String expected = "MyRecord[value=" + longStr + "]";
            return expected.equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testConcatRecordToString: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testConcatLongObject: " + testConcatLongObject());
        System.out.println("testConcatTwoLongObjects: " + testConcatTwoLongObjects());
        System.out.println("testConcatRecordToString: " + testConcatRecordToString());
    }
}
