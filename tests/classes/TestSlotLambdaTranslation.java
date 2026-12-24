import java.util.ArrayList;
import java.util.List;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * Adapted from OpenJDK test/jdk/jdk/lambda/LambdaTranslationTest2.java
 * Tests lambda translation including bridges, boxing, widening, method refs.
 */
public class TestSlotLambdaTranslation {

    final String dummy = "dummy";

    // --- Test 1: Basic lambdas with capture ---
    public static int testLambdas() {
        Predicate<String> isEmpty = s -> s.isEmpty();
        if (!isEmpty.test("")) return -1;
        if (isEmpty.test("foo")) return -2;

        Predicate<Object> oIsEmpty = s -> ((String) s).isEmpty();
        if (!oIsEmpty.test("")) return -3;
        if (oIsEmpty.test("foo")) return -4;

        Predicate<Object> alwaysTrue = o -> true;
        if (!alwaysTrue.test("")) return -5;
        if (!alwaysTrue.test(null)) return -6;

        Predicate<Object> alwaysFalse = o -> false;
        if (alwaysFalse.test("")) return -7;
        if (alwaysFalse.test(null)) return -8;

        // local capture
        String foo = "foo";
        Predicate<String> equalsFoo = s -> s.equals(foo);
        if (equalsFoo.test("")) return -9;
        if (!equalsFoo.test("foo")) return -10;

        Function<Object, Object> ident = s -> s;
        if (!"blarf".equals(ident.apply("blarf"))) return -11;
        if (ident.apply("wooga") != "wooga") return -12; // identity check

        // constant capture
        Function<Object, Object> prefixer = s -> "p" + s;
        if (!"pblarf".equals(prefixer.apply("blarf"))) return -13;

        return 1;
    }

    // --- Test 2: Lambda bridges (interface specialization) ---
    interface Supplier<T> {
        T make();
    }

    interface StringFactory extends Supplier<String> { }

    interface StringFactory2 extends Supplier<String> {
        String make();
    }

    public static int testBridges() {
        Supplier<String> of = () -> "y";
        Supplier<?> ef = () -> "z";

        if (!"y".equals(of.make())) return -1;
        if (!"y".equals(((Supplier<?>) of).make())) return -2;
        if (!"y".equals(((Supplier) of).make())) return -3;
        if (!"z".equals(ef.make())) return -4;
        if (!"z".equals(((Supplier) ef).make())) return -5;
        return 1;
    }

    public static int testBridgesImplicitSpecialization() {
        StringFactory sf = () -> "x";

        if (!"x".equals(sf.make())) return -1;
        if (!"x".equals(((Supplier<String>) sf).make())) return -2;
        if (!"x".equals(((Supplier<?>) sf).make())) return -3;
        if (!"x".equals(((Supplier) sf).make())) return -4;
        return 1;
    }

    public static int testBridgesExplicitSpecialization() {
        StringFactory2 sf = () -> "x";

        if (!"x".equals(sf.make())) return -1;
        if (!"x".equals(((Supplier<String>) sf).make())) return -2;
        if (!"x".equals(((Supplier<?>) sf).make())) return -3;
        if (!"x".equals(((Supplier) sf).make())) return -4;
        return 1;
    }

    // --- Test 3: Method references ---
    static Integer count(String s) { return s.length(); }
    static int icount(String s) { return s.length(); }

    interface SA {
        Integer doit(String s);
    }

    public static int testMethodRefs() {
        SA a = TestSlotLambdaTranslation::count;
        if (!Integer.valueOf(5).equals(a.doit("howdy"))) return -1;

        a = TestSlotLambdaTranslation::icount;
        if (!Integer.valueOf(6).equals(a.doit("shower"))) return -2;
        return 1;
    }

    // --- Test 4: Constructor refs ---
    public static int testConstructorRef() {
        Supplier<List<String>> lf = ArrayList<String>::new;
        List<String> list = lf.make();
        if (!(list instanceof ArrayList)) return -1;
        if (list == lf.make()) return -2; // must be different instance
        list.add("a");
        if (!"[a]".equals(list.toString())) return -3;
        return 1;
    }

    // --- Test 5: Private method ref ---
    private static String privateMethod() { return "private"; }

    public static int testPrivateMethodRef() {
        Supplier<String> sf = TestSlotLambdaTranslation::privateMethod;
        if (!"private".equals(sf.make())) return -1;
        return 1;
    }

    // --- Test 6: Arg casting adaptation ---
    static boolean cc(Object o) {
        return ((String) o).equals("foo");
    }

    public static int testArgCastingAdaptation() {
        Predicate<String> p = TestSlotLambdaTranslation::cc;
        if (!p.test("foo")) return -1;
        if (p.test("bar")) return -2;
        return 1;
    }

    // --- Test 7: Extends SAM interface ---
    interface SonOfPredicate<T> extends Predicate<T> { }

    public static int testExtendsSAM() {
        SonOfPredicate<String> p = s -> s.isEmpty();
        if (!p.test("")) return -1;
        if (p.test("foo")) return -2;
        return 1;
    }

    // --- Test 8: Boxing to Object (Math.max via Op<Integer>) ---
    interface Op<T> {
        T op(T a, T b);
    }

    public static int testBoxToObject() {
        Op<Integer> maxer = Math::max;
        if ((int) maxer.op(3, 5) != 5) return -1;
        if ((int) maxer.op(-10, -20) != -10) return -2;
        if ((int) maxer.op(100, 100) != 100) return -3;
        return 1;
    }

    // --- Test 9: Primitive widening through interface ---
    interface WidenI {
        String m(byte a0, short a1, char a2, int a3);
    }

    static String pwI1(int a0, int a1, int a2, int a3) {
        return "" + a0 + "," + a1 + "," + a2 + "," + a3;
    }

    public static int testPrimitiveWidening() {
        WidenI wi = TestSlotLambdaTranslation::pwI1;
        String result = wi.m((byte) 1, (short) 2, (char) 3, 4);
        if (!"1,2,3,4".equals(result)) return -1;
        return 1;
    }

    // --- Test 10: Unboxing through interface ---
    interface Unbox {
        int m(Integer a);
    }

    static int unbox(int a) { return a * 2; }

    public static int testUnboxing() {
        Unbox u = TestSlotLambdaTranslation::unbox;
        if (u.m(Integer.valueOf(21)) != 42) return -1;
        return 1;
    }

    // --- Test 11: Boxing through interface ---
    interface BoxI {
        Integer m(int a);
    }

    static Integer box(Integer a) { return a + 1; }

    public static int testBoxing() {
        BoxI b = TestSlotLambdaTranslation::box;
        if (b.m(41) != 42) return -1;
        return 1;
    }

    // --- Test 12: Protected method ref ---
    protected static String protectedMethod() { return "protected"; }

    public static int testProtectedMethodRef() {
        Supplier<String> sf = TestSlotLambdaTranslation::protectedMethod;
        if (!"protected".equals(sf.make())) return -1;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testLambdas: " + testLambdas());
        System.out.println("testBridges: " + testBridges());
        System.out.println("testBridgesImplicitSpecialization: " + testBridgesImplicitSpecialization());
        System.out.println("testBridgesExplicitSpecialization: " + testBridgesExplicitSpecialization());
        System.out.println("testMethodRefs: " + testMethodRefs());
        System.out.println("testConstructorRef: " + testConstructorRef());
        System.out.println("testPrivateMethodRef: " + testPrivateMethodRef());
        System.out.println("testArgCastingAdaptation: " + testArgCastingAdaptation());
        System.out.println("testExtendsSAM: " + testExtendsSAM());
        System.out.println("testBoxToObject: " + testBoxToObject());
        System.out.println("testPrimitiveWidening: " + testPrimitiveWidening());
        System.out.println("testUnboxing: " + testUnboxing());
        System.out.println("testBoxing: " + testBoxing());
        System.out.println("testProtectedMethodRef: " + testProtectedMethodRef());
    }
}
