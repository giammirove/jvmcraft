import java.lang.reflect.*;

/**
 * Tests java.lang.reflect — Method.invoke, Field.get/set, Constructor.newInstance.
 */
public class TestSlotReflection {

    public int value;
    public static int staticValue = 0;

    public TestSlotReflection() { this.value = 0; }
    public TestSlotReflection(int v) { this.value = v; }

    public int getValue() { return value; }
    public void setValue(int v) { this.value = v; }
    public static int staticAdd(int a, int b) { return a + b; }

    // Method.invoke on a static method
    public static int testMethodInvokeStatic() {
        try {
            Method m = TestSlotReflection.class.getMethod("staticAdd", int.class, int.class);
            Object r = m.invoke(null, 3, 4);
            return ((Integer) r) == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeStatic: " + t); return -99; }
    }

    // Method.invoke on an instance method
    public static int testMethodInvokeVirtual() {
        try {
            TestSlotReflection obj = new TestSlotReflection(55);
            Method m = TestSlotReflection.class.getMethod("getValue");
            Object r = m.invoke(obj);
            return ((Integer) r) == 55 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeVirtual: " + t); return -99; }
    }

    // Method.invoke void method with side effect
    public static int testMethodInvokeVoid() {
        try {
            TestSlotReflection obj = new TestSlotReflection();
            Method m = TestSlotReflection.class.getMethod("setValue", int.class);
            m.invoke(obj, 88);
            return obj.value == 88 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeVoid: " + t); return -99; }
    }

    // Field.get and Field.set for instance fields
    public static int testFieldGetSet() {
        try {
            TestSlotReflection obj = new TestSlotReflection(10);
            Field f = TestSlotReflection.class.getField("value");
            int old = f.getInt(obj);
            f.setInt(obj, 99);
            int now = f.getInt(obj);
            return (old == 10 && now == 99) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFieldGetSet: " + t); return -99; }
    }

    // Field.get and Field.set for static fields
    public static int testStaticFieldGetSet() {
        try {
            Field f = TestSlotReflection.class.getField("staticValue");
            f.setInt(null, 77);
            int r = f.getInt(null);
            return r == 77 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStaticFieldGetSet: " + t); return -99; }
    }

    // Constructor.newInstance
    public static int testConstructorNewInstance() {
        try {
            Constructor<TestSlotReflection> ctor = TestSlotReflection.class.getConstructor(int.class);
            TestSlotReflection obj = ctor.newInstance(123);
            return obj.value == 123 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConstructorNewInstance: " + t); return -99; }
    }

    // Class.forName + method invoke
    public static int testClassForName() {
        try {
            Class<?> cls = Class.forName("TestSlotReflection");
            Method m = cls.getMethod("staticAdd", int.class, int.class);
            Object r = m.invoke(null, 10, 20);
            return ((Integer) r) == 30 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testClassForName: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testMethodInvokeStatic: " + testMethodInvokeStatic());
        System.out.println("testMethodInvokeVirtual: " + testMethodInvokeVirtual());
        System.out.println("testMethodInvokeVoid: " + testMethodInvokeVoid());
        System.out.println("testFieldGetSet: " + testFieldGetSet());
        System.out.println("testStaticFieldGetSet: " + testStaticFieldGetSet());
        System.out.println("testConstructorNewInstance: " + testConstructorNewInstance());
        System.out.println("testClassForName: " + testClassForName());
    }
}
