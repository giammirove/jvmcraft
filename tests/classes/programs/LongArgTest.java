import java.util.function.*;

public class LongArgTest {
    // Basic long operations
    public static long add(long a, long b) { return a + b; }
    public static int mixed(int a, long b, int c) { return a + (int)b + c; }
    public int instance(Object o, long v, boolean f) { return (int)v + (f ? 1 : 0); }
    
    // Double operations
    public static double addD(double a, double b) { return a + b; }
    public static int mixedD(int a, double b, int c) { return a + (int)b + c; }
    
    // Lambda with long
    interface LongOp { long apply(long x); }
    
    // String concat with long (the failing case)
    public static String concatLong(long v) { return "v=" + v; }
    public static String concatDouble(double v) { return "d=" + v; }
    public static String concatMixed(String s, long l, int i) { return s + l + "+" + i; }
    
    public static void main(String[] args) {
        // Test 1: basic long
        System.out.println(add(100L, 200L) == 300L ? "PASS" : "FAIL add");
        
        // Test 2: mixed args
        System.out.println(mixed(1, 2L, 3) == 6 ? "PASS" : "FAIL mixed");
        
        // Test 3: instance with long
        LongArgTest t = new LongArgTest();
        System.out.println(t.instance("x", 99L, true) == 100 ? "PASS" : "FAIL instance");
        
        // Test 4: double
        System.out.println(addD(1.5, 2.5) == 4.0 ? "PASS" : "FAIL addD");
        System.out.println(mixedD(1, 2.0, 3) == 6 ? "PASS" : "FAIL mixedD");
        
        // Test 5: lambda with long
        LongOp doubler = x -> x * 2;
        System.out.println(doubler.apply(21L) == 42L ? "PASS" : "FAIL lambda");
        
        // Test 6: String concat with long
        System.out.println(concatLong(42L));
        System.out.println(concatDouble(3.14));
        System.out.println(concatMixed("a", 1L, 2));
        
        System.out.println("OK");
    }
}
