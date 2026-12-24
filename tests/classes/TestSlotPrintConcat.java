/**
 * Minimal reproduction of the System.out.println(concat) stack corruption.
 * Each test adds one more type to narrow down when the corruption starts.
 */
public class TestSlotPrintConcat {

    public static int test1_printInt() {
        try { System.out.println(42 + ""); return 1; }
        catch (Throwable t) { return -1; }
    }

    public static int test2_printLong() {
        try { System.out.println(100L + ""); return 1; }
        catch (Throwable t) { return -1; }
    }

    public static int test3_printIntLong() {
        try {
            int a = 42;
            long b = 100L;
            System.out.println(a + " " + b);
            return 1;
        } catch (Throwable t) { return -1; }
    }

    public static int test4_printIntLongObj() {
        try {
            int a = 42;
            long b = 100L;
            Object c = "X";
            System.out.println(a + " " + b + " " + c);
            return 1;
        } catch (Throwable t) { return -1; }
    }

    public static int test5_printIntLongObjBool() {
        try {
            int a = 42;
            long b = 100L;
            Object c = "X";
            boolean e = true;
            System.out.println(a + " " + b + " " + c + " " + e);
            return 1;
        } catch (Throwable t) { return -1; }
    }

    // Same as test5 but split: concat first, then println
    public static int test6_splitConcatPrint() {
        try {
            int a = 42;
            long b = 100L;
            Object c = "X";
            boolean e = true;
            String s = a + " " + b + " " + c + " " + e;
            System.out.println(s);
            return 1;
        } catch (Throwable t) { return -1; }
    }

    public static void main(String[] args) {
        System.out.println("test1_printInt: " + test1_printInt());
        System.out.println("test2_printLong: " + test2_printLong());
        System.out.println("test3_printIntLong: " + test3_printIntLong());
        System.out.println("test4_printIntLongObj: " + test4_printIntLongObj());
        System.out.println("test5_printIntLongObjBool: " + test5_printIntLongObjBool());
        System.out.println("test6_splitConcatPrint: " + test6_splitConcatPrint());
    }
}
