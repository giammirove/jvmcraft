/**
 * Tests record toString() which uses ObjectMethods.bootstrap → StringConcatFactory.
 * This exercises the same code path as EitherCodec.toString() in Minecraft.
 */
public class TestSlotRecordToString {

    // A simple class with a long toString
    static class LongName {
        private String name;
        LongName(String n) { this.name = n; }
        public String toString() { return name; }
    }

    // A record with two Object fields (mimics EitherCodec)
    record Pair(Object first, Object second) {}

    // Test: record toString with short fields
    public static int testRecordShort() {
        try {
            Pair p = new Pair("hello", "world");
            String result = p.toString();
            return "Pair[first=hello, second=world]".equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testRecordShort: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    // Test: record toString with one long field (>47 chars)
    public static int testRecordLongField() {
        try {
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 20; i++) sb.append("abcdefg");
            String longStr = sb.toString(); // 140 chars

            Pair p = new Pair(new LongName(longStr), "short");
            String result = p.toString();
            String expected = "Pair[first=" + longStr + ", second=short]";
            return expected.equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testRecordLongField: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    // Test: record toString with two long fields
    public static int testRecordTwoLongFields() {
        try {
            StringBuilder sb1 = new StringBuilder();
            for (int i = 0; i < 20; i++) sb1.append("ABCDEFG");
            StringBuilder sb2 = new StringBuilder();
            for (int i = 0; i < 15; i++) sb2.append("1234567890");

            Pair p = new Pair(new LongName(sb1.toString()), new LongName(sb2.toString()));
            String result = p.toString();
            String expected = "Pair[first=" + sb1.toString() + ", second=" + sb2.toString() + "]";
            return expected.equals(result) ? 1 : -1;
        } catch (Throwable t) {
            System.out.println("testRecordTwoLongFields: " + t);
            t.printStackTrace();
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testRecordShort: " + testRecordShort());
        System.out.println("testRecordLongField: " + testRecordLongField());
        System.out.println("testRecordTwoLongFields: " + testRecordTwoLongFields());
    }
}
