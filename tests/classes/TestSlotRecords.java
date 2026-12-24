import java.lang.invoke.CallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.runtime.ObjectMethods;

/**
 * Tests Java records (invokedynamic -> ObjectMethods.bootstrap) and
 * direct ObjectMethods.bootstrap calls for varargs MethodHandle[] packing.
 */
public class TestSlotRecords {

    // === Simple record with one component ===
    record Point1(int x) {}

    // === Record with two components ===
    record Point2(int x, int y) {}

    // === Record with three components (multiple varargs) ===
    record Point3(int x, int y, int z) {}

    // === Record with Object field ===
    record Named(String name, int value) {}

    // === Empty record (zero varargs) ===
    record Empty() {}

    // --- Tests using implicit invokedynamic (record hashCode/equals/toString) ---

    public static int testRecordHashCode1() {
        Point1 p = new Point1(42);
        int h = p.hashCode();
        // record hashCode for single int field: just the value itself (31*0 + 42 = 42)
        // Actually it's Objects.hash-style: result = 31 * result + hash(component)
        // For single component: 31*0 + Integer.hashCode(42) = 42
        return h == 42 ? 1 : 0;
    }

    public static int testRecordHashCode2() {
        Point2 a = new Point2(6, 7);
        Point2 b = new Point2(6, 7);
        // Same values => same hashCode
        return a.hashCode() == b.hashCode() ? 1 : 0;
    }

    public static int testRecordHashCodeDiffers() {
        Point2 a = new Point2(1, 2);
        Point2 b = new Point2(2, 1);
        // Different order => likely different hash (31*1+2 != 31*2+1)
        return a.hashCode() != b.hashCode() ? 1 : 0;
    }

    public static int testRecordEquals() {
        Point2 a = new Point2(10, 20);
        Point2 b = new Point2(10, 20);
        Point2 c = new Point2(10, 21);
        if (!a.equals(b)) return 0;
        if (a.equals(c)) return 0;
        if (a.equals(null)) return 0;
        if (a.equals("not a point")) return 0;
        return 1;
    }

    public static int testRecordEqualsSelf() {
        Point3 p = new Point3(1, 2, 3);
        return p.equals(p) ? 1 : 0;
    }

    public static int testRecordToString() {
        Point2 p = new Point2(8, 9);
        String s = p.toString();
        // Records produce "ClassName[field1=val1, field2=val2]"
        return s.equals("Point2[x=8, y=9]") ? 1 : 0;
    }

    public static int testRecordToString3() {
        Point3 p = new Point3(1, 2, 3);
        String s = p.toString();
        return s.equals("Point3[x=1, y=2, z=3]") ? 1 : 0;
    }

    public static int testRecordToStringNamed() {
        Named n = new Named("hello", 42);
        String s = n.toString();
        return s.equals("Named[name=hello, value=42]") ? 1 : 0;
    }

    public static int testEmptyRecordEquals() {
        Empty a = new Empty();
        Empty b = new Empty();
        if (!a.equals(b)) return 0;
        if (a.equals(null)) return 0;
        return 1;
    }

    public static int testEmptyRecordHashCode() {
        Empty a = new Empty();
        Empty b = new Empty();
        return a.hashCode() == b.hashCode() ? 1 : 0;
    }

    public static int testEmptyRecordToString() {
        Empty e = new Empty();
        return e.toString().equals("Empty[]") ? 1 : 0;
    }

    // --- Tests using direct ObjectMethods.bootstrap API ---

    public static class Widget {
        private final int id;
        private final String name;
        Widget(int id, String name) { this.id = id; this.name = name; }
        public int id() { return id; }
        public String name() { return name; }
    }

    public static int testDirectBootstrapHashCode() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle[] getters = new MethodHandle[] {
            lookup.findGetter(Widget.class, "id", int.class),
            lookup.findGetter(Widget.class, "name", String.class)
        };
        MethodType hashType = MethodType.methodType(int.class, Widget.class);
        CallSite cs = (CallSite) ObjectMethods.bootstrap(
            lookup, "hashCode", hashType, Widget.class, "id;name", getters);
        MethodHandle handle = cs.dynamicInvoker();
        Widget w1 = new Widget(5, "test");
        Widget w2 = new Widget(5, "test");
        int h1 = (int) handle.invokeExact(w1);
        int h2 = (int) handle.invokeExact(w2);
        return h1 == h2 ? 1 : 0;
    }

    public static int testDirectBootstrapEquals() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle[] getters = new MethodHandle[] {
            lookup.findGetter(Widget.class, "id", int.class),
            lookup.findGetter(Widget.class, "name", String.class)
        };
        MethodType eqType = MethodType.methodType(boolean.class, Widget.class, Object.class);
        CallSite cs = (CallSite) ObjectMethods.bootstrap(
            lookup, "equals", eqType, Widget.class, "id;name", getters);
        MethodHandle handle = cs.dynamicInvoker();
        Widget w1 = new Widget(7, "abc");
        Widget w2 = new Widget(7, "abc");
        Widget w3 = new Widget(7, "xyz");
        boolean eq12 = (boolean) handle.invokeExact(w1, (Object) w2);
        boolean eq13 = (boolean) handle.invokeExact(w1, (Object) w3);
        if (!eq12) return 0;
        if (eq13) return 0;
        return 1;
    }

    public static int testDirectBootstrapToString() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle[] getters = new MethodHandle[] {
            lookup.findGetter(Widget.class, "id", int.class),
            lookup.findGetter(Widget.class, "name", String.class)
        };
        MethodType toStrType = MethodType.methodType(String.class, Widget.class);
        CallSite cs = (CallSite) ObjectMethods.bootstrap(
            lookup, "toString", toStrType, Widget.class, "id;name", getters);
        MethodHandle handle = cs.dynamicInvoker();
        Widget w = new Widget(42, "hello");
        String s = (String) handle.invokeExact(w);
        return s.equals("Widget[id=42, name=hello]") ? 1 : 0;
    }

    // Test single-accessor varargs (the exact bug scenario)
    public static int testDirectBootstrapSingleAccessor() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle[] getters = new MethodHandle[] {
            lookup.findGetter(Widget.class, "id", int.class)
        };
        MethodType hashType = MethodType.methodType(int.class, Widget.class);
        CallSite cs = (CallSite) ObjectMethods.bootstrap(
            lookup, "hashCode", hashType, Widget.class, "id", getters);
        MethodHandle handle = cs.dynamicInvoker();
        Widget w = new Widget(99, "x");
        int h = (int) handle.invokeExact(w);
        // hashCode of single int component: 31*0 + 99 = 99
        return h == 99 ? 1 : 0;
    }
}
