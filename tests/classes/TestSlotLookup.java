import java.lang.invoke.*;
import java.lang.reflect.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;

/**
 * Tests MethodHandles.Lookup — findStatic, findVirtual, findConstructor, findGetter/Setter.
 */
public class TestSlotLookup {

    int instanceField = 0;
    static int staticField = 0;

    static int staticMethod(int x) { return x * 3; }
    int virtualMethod(int x) { return x + instanceField; }

    TestSlotLookup(int val) { this.instanceField = val; }
    TestSlotLookup() { this.instanceField = 0; }

    // findStatic
    public static int testFindStatic() {
        try {
            MethodHandle mh = lookup().findStatic(TestSlotLookup.class, "staticMethod",
                methodType(int.class, int.class));
            int r = (int) mh.invokeExact(7);
            return r == 21 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFindStatic: " + t); return -99; }
    }

    // findVirtual
    public static int testFindVirtual() {
        try {
            MethodHandle mh = lookup().findVirtual(TestSlotLookup.class, "virtualMethod",
                methodType(int.class, int.class));
            TestSlotLookup obj = new TestSlotLookup(10);
            int r = (int) mh.invoke(obj, 5);
            return r == 15 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFindVirtual: " + t); return -99; }
    }

    // findConstructor
    public static int testFindConstructor() {
        try {
            MethodHandle mh = lookup().findConstructor(TestSlotLookup.class,
                methodType(void.class, int.class));
            TestSlotLookup obj = (TestSlotLookup) mh.invoke(42);
            return obj.instanceField == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFindConstructor: " + t); return -99; }
    }

    // findGetter / findSetter for instance fields
    public static int testFindGetterSetter() {
        try {
            MethodHandle setter = lookup().findSetter(TestSlotLookup.class, "instanceField", int.class);
            MethodHandle getter = lookup().findGetter(TestSlotLookup.class, "instanceField", int.class);
            TestSlotLookup obj = new TestSlotLookup();
            setter.invoke(obj, 77);
            int r = (int) getter.invoke(obj);
            return r == 77 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFindGetterSetter: " + t); return -99; }
    }

    // findStaticGetter / findStaticSetter
    public static int testFindStaticGetterSetter() {
        try {
            MethodHandle setter = lookup().findStaticSetter(TestSlotLookup.class, "staticField", int.class);
            MethodHandle getter = lookup().findStaticGetter(TestSlotLookup.class, "staticField", int.class);
            setter.invoke(123);
            int r = (int) getter.invoke();
            return r == 123 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFindStaticGetterSetter: " + t); return -99; }
    }

    // bind: bindTo creates a bound method handle
    public static int testBindTo() {
        try {
            MethodHandle mh = lookup().findVirtual(TestSlotLookup.class, "virtualMethod",
                methodType(int.class, int.class));
            TestSlotLookup obj = new TestSlotLookup(100);
            MethodHandle bound = mh.bindTo(obj);
            int r = (int) bound.invoke(5);
            return r == 105 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testBindTo: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testFindStatic: " + testFindStatic());
        System.out.println("testFindVirtual: " + testFindVirtual());
        System.out.println("testFindConstructor: " + testFindConstructor());
        System.out.println("testFindGetterSetter: " + testFindGetterSetter());
        System.out.println("testFindStaticGetterSetter: " + testFindStaticGetterSetter());
        System.out.println("testBindTo: " + testBindTo());
    }
}
