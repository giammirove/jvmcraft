/**
 * Tests derived from OpenJDK regression tests for bridge method dispatch.
 * These are the exact patterns that cause AbstractMethodError when bridge
 * methods are not handled correctly during invokeinterface.
 *
 * From: test/langtools/tools/javac/generics/6245699/
 *       test/langtools/tools/javac/generics/MissingBridge.java
 */
public class TestSlotBridgeMethods {

    // === OpenJDK Bug 5021445: MissingBridge ===
    // "Calling inherited generics method via interface causes AbstractMethodError"
    //
    // GenObject<T>.foo(T) erases to foo(Object).
    // TestInterface.foo(String) requires foo(String) in the vtable.
    // The compiler must generate a bridge: foo(String) -> foo(Object) [cast to String]
    // invokeinterface TestInterface.foo(String) must find the bridge.

    static class GenObject<T> {
        public void foo(T obj) {}
    }

    interface TestInterface {
        void foo(String blah);
    }

    static class MissingBridgeImpl extends GenObject<String> implements TestInterface {
        // no override — relies on bridge method
    }

    public static int testMissingBridge() {
        MissingBridgeImpl test = new MissingBridgeImpl();
        TestInterface test2 = test;
        // Direct call (invokevirtual) — works
        test.foo("direct");
        // Interface call (invokeinterface) — fails without bridge
        test2.foo("interface");
        return 1;
    }

    // === OpenJDK Bug 6245699: Final method bridge ===
    // "Missing bridge for final method (gives AbstractMethodError at runtime)"

    interface Interface6245699 {
        Base6245699 method();
    }

    static class Base6245699 {
        public final Derived6245699 method() { return new Derived6245699(); }
    }

    static class Derived6245699 extends Base6245699 implements Interface6245699 {}

    public static int testFinalMethodBridge() {
        Interface6245699 x = new Derived6245699();
        Object result = x.method();
        if (result == null) return -1;
        if (!(result instanceof Derived6245699)) return -2;
        return 1;
    }

    // === OpenJDK Bug 6270396: Generic final bridge (T6245699a) ===
    // Foo<T>.doIt() erases to doIt()Object, but IBar.doIt() returns String.

    static class Foo<T> {
        public final T doIt() { return null; }
    }

    interface IBar {
        String doIt();
    }

    static class Bar extends Foo<String> implements IBar {}

    public static int testGenericFinalBridge() {
        IBar b = new Bar();
        String x = b.doIt();
        // x should be null (from Foo.doIt)
        if (x != null) return -1;
        return 1;
    }

    // === OpenJDK Bug 6245699c: Generic method with args ===
    // Base<T>.method(T) erases to method(Object).
    // Interface.method(String) needs a bridge.

    interface InterfaceWithArg {
        void method(String arg);
    }

    static class BaseGeneric<T> {
        public final void method(T arg) {}
    }

    static class DerivedGenericArg extends BaseGeneric<String> implements InterfaceWithArg {}

    public static int testGenericArgBridge() {
        InterfaceWithArg x = new DerivedGenericArg();
        x.method("test");
        return 1;
    }

    // === OpenJDK DefaultMethodRegressionTests: overloaded methods with defaults ===
    // Bug: JVM didn't find some overloaded methods in specific vtable layouts.

    interface K {
        int bbb(Long l);
    }

    interface I extends K {
        default void aaa() {}
        default void aab() {}
        default void aac() {}

        default int bbb(Integer i) { return 22; }
        default int bbb(Float f) { return 33; }
        default int bbb(Long l) { return 44; }
        default int bbb(Double d) { return 55; }
        default int bbb(String s) { return 66; }

        default void caa() {}
        default void cab() {}
        default void cac() {}
    }

    static class C implements I {}

    public static int testLostOverloadedMethod() {
        C c = new C();
        if (c.bbb(Integer.valueOf(1)) != 22) return -1;
        if (c.bbb(Float.valueOf(1.1f)) != 33) return -2;
        if (c.bbb(Long.valueOf(1L)) != 44) return -3;
        if (c.bbb(Double.valueOf(0.01)) != 55) return -4;
        if (c.bbb("") != 66) return -5;
        return 1;
    }

    // Also test through the interface reference
    public static int testOverloadedViaInterface() {
        I i = new C();
        if (i.bbb(Integer.valueOf(1)) != 22) return -1;
        if (i.bbb(Float.valueOf(1.1f)) != 33) return -2;
        if (i.bbb(Long.valueOf(1L)) != 44) return -3;
        if (i.bbb(Double.valueOf(0.01)) != 55) return -4;
        if (i.bbb("") != 66) return -5;

        // Through parent interface K
        K k = new C();
        if (k.bbb(Long.valueOf(99L)) != 44) return -6;
        return 1;
    }

    // === Bridge with Comparable (very common in Minecraft) ===
    // Enum implements Comparable<E>, compareTo erases to compareTo(Object).
    // invokeinterface Comparable.compareTo(Object) must find the bridge.

    interface Rankable {
        int rank();
    }

    static abstract class AbstractRankable<T extends AbstractRankable<T>> implements Comparable<T>, Rankable {
        public int compareTo(T other) {
            return Integer.compare(this.rank(), other.rank());
        }
    }

    static class ConcreteRanked extends AbstractRankable<ConcreteRanked> {
        private final int r;
        ConcreteRanked(int r) { this.r = r; }
        public int rank() { return r; }
    }

    public static int testComparableBridge() {
        ConcreteRanked a = new ConcreteRanked(1);
        ConcreteRanked b = new ConcreteRanked(2);
        Comparable<ConcreteRanked> ca = a;
        if (ca.compareTo(b) >= 0) return -1;
        if (ca.compareTo(a) != 0) return -2;
        return 1;
    }

    // === Bridge with Iterable pattern (common in Minecraft registries) ===
    static class TypedList<E> implements Iterable<E> {
        private final java.util.List<E> inner = new java.util.ArrayList<>();
        void add(E e) { inner.add(e); }
        public java.util.Iterator<E> iterator() { return inner.iterator(); }
    }

    interface StringSource {
        java.util.Iterator<String> iterator();
    }

    static class StringList extends TypedList<String> implements StringSource {}

    public static int testIterableBridge() {
        StringList sl = new StringList();
        sl.add("hello");
        sl.add("world");
        StringSource src = sl;
        java.util.Iterator<String> it = src.iterator();
        if (!it.hasNext()) return -1;
        if (!"hello".equals(it.next())) return -2;
        if (!"world".equals(it.next())) return -3;
        return 1;
    }

    // === Return type bridge (covariant override via generics) ===
    interface Factory<T> {
        T create();
    }

    static class AbstractFactory<T> {
        public T create() { return null; }
    }

    static class StringFactory extends AbstractFactory<String> implements Factory<String> {
        public String create() { return "created"; }
    }

    public static int testReturnTypeBridge() {
        Factory<String> f = new StringFactory();
        Object result = f.create();
        if (!"created".equals(result)) return -1;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testMissingBridge: " + testMissingBridge());
        System.out.println("testFinalMethodBridge: " + testFinalMethodBridge());
        System.out.println("testGenericFinalBridge: " + testGenericFinalBridge());
        System.out.println("testGenericArgBridge: " + testGenericArgBridge());
        System.out.println("testLostOverloadedMethod: " + testLostOverloadedMethod());
        System.out.println("testOverloadedViaInterface: " + testOverloadedViaInterface());
        System.out.println("testComparableBridge: " + testComparableBridge());
        System.out.println("testIterableBridge: " + testIterableBridge());
        System.out.println("testReturnTypeBridge: " + testReturnTypeBridge());
    }
}
