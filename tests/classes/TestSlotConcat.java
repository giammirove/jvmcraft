/**
 * Isolate StringConcat stack corruption.
 * The bug: getstatic System.out pushed BEFORE concat, then concat's MH chain
 * corrupts that stack slot. Tests narrow down which concat type triggers it.
 */
public class TestSlotConcat {

    // Pattern: push value on stack, do concat, verify stack value intact
    // Uses a local variable to avoid getstatic complications

    // Test 1: simple string + string
    public static int testConcatStrStr() {
        Object marker = System.out;  // save ref
        String s = "hello" + " world";
        if (System.out != marker) return -1;  // corrupted
        if (s == null) return -2;
        return 1;
    }

    // Test 2: int + string
    public static int testConcatIntStr() {
        Object marker = System.out;
        String s = 42 + " hello";
        if (System.out != marker) return -1;
        if (s == null) return -2;
        return 1;
    }

    // Test 3: long + string
    public static int testConcatLongStr() {
        Object marker = System.out;
        long v = 100L;
        String s = v + " hello";
        if (System.out != marker) return -1;
        if (s == null) return -2;
        return 1;
    }

    // Test 4: int + " " + long (the minimal failing pattern from Ctor6Test)
    public static int testConcatIntSpaceLong() {
        Object marker = System.out;
        int a = 42;
        long b = 100L;
        String s = a + " " + b;
        if (System.out != marker) return -1;
        if (s == null) return -2;
        return 1;
    }

    // Test 5: int + " " + long + " " + Object
    public static int testConcatIntLongObj() {
        Object marker = System.out;
        int a = 42;
        long b = 100L;
        Object c = "hello";
        String s = a + " " + b + " " + c;
        if (System.out != marker) return -1;
        if (s == null) return -2;
        return 1;
    }

    // Test 6: int + " " + long + " " + Object + " " + boolean (the Ctor6Test pattern)
    public static int testConcatIntLongObjBool() {
        Object marker = System.out;
        int a = 42;
        long b = 100L;
        Object c = "hello";
        boolean e = true;
        String s = a + " " + b + " " + c + " " + e;
        if (System.out != marker) return -1;
        if (s == null) return -2;
        return 1;
    }

    // Test 7: THE exact Ctor6Test pattern — getstatic, concat, invokevirtual
    public static int testPrintlnConcat() {
        try {
            int a = 42;
            long b = 100L;
            Object c = "hello";
            boolean e = true;
            System.out.println(a + " " + b + " " + c + " " + e);
            return 1;
        } catch (Throwable t) {
            return -1;
        }
    }

    // Test 8: getstatic BEFORE concat — isolates the stack issue
    public static int testGestaticBeforeConcat() {
        Object out = System.out;  // getstatic
        int a = 42;
        long b = 100L;
        String s = a + " " + b;  // concat may corrupt stack
        // Is 'out' still the same object?
        if (out != System.out) return -1;
        if (out == null) return -2;
        if (s == null) return -3;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testConcatStrStr: " + testConcatStrStr());
        System.out.println("testConcatIntStr: " + testConcatIntStr());
        System.out.println("testConcatLongStr: " + testConcatLongStr());
        System.out.println("testConcatIntSpaceLong: " + testConcatIntSpaceLong());
        System.out.println("testConcatIntLongObj: " + testConcatIntLongObj());
        System.out.println("testConcatIntLongObjBool: " + testConcatIntLongObjBool());
        System.out.println("testPrintlnConcat: " + testPrintlnConcat());
        System.out.println("testGestaticBeforeConcat: " + testGestaticBeforeConcat());
    }
}
