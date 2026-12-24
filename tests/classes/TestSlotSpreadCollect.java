import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * From openjdk-src/test/jdk/java/lang/invoke/SpreadCollectTest.java
 * Tests asSpreader and asCollector on MethodHandles.
 */
public class TestSlotSpreadCollect {

    static String join(String a, String b, String c) { return a + "," + b + "," + c; }
    static int sum(int a, int b, int c) { return a + b + c; }
    static Object[] passThrough(Object[] arr) { return arr; }

    // asSpreader: spread an Object[] into individual arguments
    public static int testAsSpreader() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotSpreadCollect.class, "join",
                methodType(String.class, String.class, String.class, String.class));
            MethodHandle spread = mh.asSpreader(String[].class, 3);
            String r = (String) spread.invoke(new String[]{"X", "Y", "Z"});
            return "X,Y,Z".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAsSpreader: " + t); return -99; }
    }

    // asSpreader with partial spread: first arg fixed, last 2 spread from array
    public static int testAsSpreaderPartial() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotSpreadCollect.class, "join",
                methodType(String.class, String.class, String.class, String.class));
            MethodHandle spread = mh.asSpreader(String[].class, 2);
            String r = (String) spread.invoke("A", new String[]{"B", "C"});
            return "A,B,C".equals(r) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAsSpreaderPartial: " + t); return -99; }
    }

    // asCollector: collect trailing arguments into an array
    public static int testAsCollector() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotSpreadCollect.class, "passThrough",
                methodType(Object[].class, Object[].class));
            MethodHandle coll = mh.asCollector(Object[].class, 3);
            Object[] r = (Object[]) coll.invoke("a", "b", "c");
            return (r.length == 3 && "a".equals(r[0]) && "b".equals(r[1]) && "c".equals(r[2])) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAsCollector: " + t); return -99; }
    }

    // asCollector with int[] — primitive array collection
    static int sumArray(int[] arr) {
        int s = 0;
        for (int v : arr) s += v;
        return s;
    }

    public static int testAsCollectorPrimitive() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotSpreadCollect.class, "sumArray",
                methodType(int.class, int[].class));
            MethodHandle coll = mh.asCollector(int[].class, 4);
            int r = (int) coll.invoke(1, 2, 3, 4);
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAsCollectorPrimitive: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testAsSpreader: " + testAsSpreader());
        System.out.println("testAsSpreaderPartial: " + testAsSpreaderPartial());
        System.out.println("testAsCollector: " + testAsCollector());
        System.out.println("testAsCollectorPrimitive: " + testAsCollectorPrimitive());
    }
}
