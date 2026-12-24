/**
 * Tests invokeinterface dispatch — covers the exact pattern that causes
 * AbstractMethodError: java/lang/Object.length()I in Minecraft (dwx$a).
 *
 * The bug: invokeinterface resolves via the constant pool's interface class,
 * but must dispatch to the RECEIVER's concrete implementation. If the receiver
 * class doesn't directly declare the method but inherits it from a superclass
 * that implements the interface, it must still be found.
 */
public class TestSlotInvokeInterface {

    // --- Test 1: Basic interface dispatch ---
    interface Sized {
        int length();
    }

    static class SimpleImpl implements Sized {
        public int length() { return 42; }
    }

    public static int testBasicInterface() {
        Sized s = new SimpleImpl();
        // invokeinterface Sized.length()I on a SimpleImpl
        if (s.length() != 42) return -1;
        return 1;
    }

    // --- Test 2: Method inherited from superclass that implements interface ---
    // This is the exact pattern causing the Minecraft crash
    static abstract class AbstractSized implements Sized {
        public int length() { return 99; }
    }

    static class ConcreteSized extends AbstractSized {
        // Does NOT override length() — must inherit from AbstractSized
    }

    public static int testInheritedInterface() {
        Sized s = new ConcreteSized();
        // invokeinterface Sized.length()I — receiver is ConcreteSized
        // but length() is defined in AbstractSized
        if (s.length() != 99) return -1;
        return 1;
    }

    // --- Test 3: Diamond inheritance — interface method from grandparent ---
    static class GrandChild extends ConcreteSized {
        // length() is TWO levels up
    }

    public static int testDeepInheritance() {
        Sized s = new GrandChild();
        if (s.length() != 99) return -1;
        return 1;
    }

    // --- Test 4: Multiple interfaces, same method name ---
    interface Measurable {
        int length();
    }

    static class MultiImpl implements Sized, Measurable {
        public int length() { return 7; }
    }

    public static int testMultipleInterfaces() {
        Sized s = new MultiImpl();
        Measurable m = new MultiImpl();
        if (s.length() != 7) return -1;
        if (m.length() != 7) return -2;
        return 1;
    }

    // --- Test 5: Interface with default method, overridden by subclass ---
    interface WithDefault {
        default int size() { return -1; }
    }

    static class OverridesDefault implements WithDefault {
        public int size() { return 100; }
    }

    static class UsesDefault implements WithDefault {
        // Uses the default implementation
    }

    public static int testDefaultMethod() {
        WithDefault a = new OverridesDefault();
        WithDefault b = new UsesDefault();
        if (a.size() != 100) return -1;
        if (b.size() != -1) return -2;
        return 1;
    }

    // --- Test 6: Interface extends interface, method inherited ---
    interface Base {
        int value();
    }

    interface Extended extends Base {
        // inherits value() from Base
    }

    static class ImplExtended implements Extended {
        public int value() { return 55; }
    }

    public static int testInterfaceExtendsInterface() {
        Extended e = new ImplExtended();
        Base b = new ImplExtended();
        if (e.value() != 55) return -1;
        if (b.value() != 55) return -2;
        return 1;
    }

    // --- Test 7: The exact Minecraft pattern — constructor calls interface method
    //     via a field set in super constructor ---
    interface Codec {
        int length();
    }

    static class MapCodec implements Codec {
        private final int len;
        MapCodec(int len) { this.len = len; }
        public int length() { return len; }
    }

    static class Registry {
        private final Codec codec;
        Registry(Codec codec) { this.codec = codec; }
        int getLength() {
            // invokeinterface Codec.length()I on the codec field
            return codec.length();
        }
    }

    static class SubRegistry extends Registry {
        SubRegistry(Codec codec) {
            super(codec);
        }
    }

    public static int testInterfaceCallInConstructor() {
        Codec c = new MapCodec(33);
        SubRegistry r = new SubRegistry(c);
        if (r.getLength() != 33) return -1;
        return 1;
    }

    // --- Test 8: CharSequence.length() — java.lang interface method ---
    public static int testCharSequenceLength() {
        CharSequence cs = "hello";
        if (cs.length() != 5) return -1;

        CharSequence sb = new StringBuilder("world!");
        if (sb.length() != 6) return -2;
        return 1;
    }

    // --- Test 9: Iterable.iterator() via for-each loop ---
    public static int testIterableInterface() {
        java.util.List<Integer> list = new java.util.ArrayList<>();
        list.add(10);
        list.add(20);
        list.add(30);
        int sum = 0;
        for (int val : list) {
            sum += val;
        }
        if (sum != 60) return -1;
        return 1;
    }

    // --- Test 10: Comparable.compareTo through interface reference ---
    public static int testComparableInterface() {
        Comparable<String> a = "apple";
        Comparable<String> b = "banana";
        if (a.compareTo("apple") != 0) return -1;
        if (a.compareTo("banana") >= 0) return -2;
        if (b.compareTo("apple") <= 0) return -3;
        return 1;
    }

    // --- Test 11: Interface method called on array element ---
    public static int testInterfaceOnArrayElement() {
        Sized[] arr = new Sized[3];
        arr[0] = new SimpleImpl();
        arr[1] = new ConcreteSized();
        arr[2] = new GrandChild();

        if (arr[0].length() != 42) return -1;
        if (arr[1].length() != 99) return -2;
        if (arr[2].length() != 99) return -3;
        return 1;
    }

    // --- Test 12: Lambda implementing an interface ---
    interface IntSupplier {
        int get();
    }

    public static int testLambdaInterface() {
        IntSupplier s = () -> 77;
        if (s.get() != 77) return -1;

        int captured = 13;
        IntSupplier s2 = () -> captured * 2;
        if (s2.get() != 26) return -2;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testBasicInterface: " + testBasicInterface());
        System.out.println("testInheritedInterface: " + testInheritedInterface());
        System.out.println("testDeepInheritance: " + testDeepInheritance());
        System.out.println("testMultipleInterfaces: " + testMultipleInterfaces());
        System.out.println("testDefaultMethod: " + testDefaultMethod());
        System.out.println("testInterfaceExtendsInterface: " + testInterfaceExtendsInterface());
        System.out.println("testInterfaceCallInConstructor: " + testInterfaceCallInConstructor());
        System.out.println("testCharSequenceLength: " + testCharSequenceLength());
        System.out.println("testIterableInterface: " + testIterableInterface());
        System.out.println("testComparableInterface: " + testComparableInterface());
        System.out.println("testInterfaceOnArrayElement: " + testInterfaceOnArrayElement());
        System.out.println("testLambdaInterface: " + testLambdaInterface());
    }
}
