import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.Arrays;

/** Calls by reflection: selection of the method, conversions, exceptions, access, and the cache of the members. */
public class TestReflectiveCalls {
    interface Shape { default String name() { return "shape"; } int sides(); }
    static class Square implements Shape { public int sides() { return 4; } }
    static class Named extends Square { public String name() { return "named"; } }
    static abstract class Unmade { Unmade() { } }
    static class Base { private String who() { return "base"; } String open() { return "base"; } }
    static class Derived extends Base { private String who() { return "derived"; } String open() { return "derived"; } }
    static class Broken { static final int VALUE; static { if (true) throw new IllegalStateException("no"); VALUE = 1; } static void run() { } Broken() { } }

    static String all(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o) {
        return z + " " + b + " " + c + " " + s + " " + i + " " + j + " " + f + " " + d + " " + o;
    }
    static boolean yes() { return true; }
    static byte small() { return -7; }
    static char letter() { return 'x'; }
    static short two() { return -300; }
    static long big() { return 1L << 40; }
    static float half() { return 0.5f; }
    static double third() { return 1.0 / 3; }
    static void nothing() { }
    static void fails(String why) throws Exception { throw new Exception(why); }

    static Method method(Class<?> c, String name) {
        return Arrays.stream(c.getDeclaredMethods()).filter(m -> m.getName().equals(name)).findFirst().get();
    }

    interface Call { Object run() throws Throwable; }

    static void show(String what, Call call) {
        String result;
        try {
            Object value = call.run();
            result = value == null ? "null" : value.getClass().getSimpleName() + " " + value;
        } catch (Throwable e) {
            result = e + " / " + e.getCause();
        }
        System.out.println(what + ": " + result);
    }

    public static int testResults() {
        for (String name : new String[] {"yes", "small", "letter", "two", "big", "half", "third", "nothing"})
            show(name, () -> method(TestReflectiveCalls.class, name).invoke(null));
        return 1;
    }

    public static int testArguments() {
        Method all = method(TestReflectiveCalls.class, "all");
        show("exact", () -> all.invoke(null, true, (byte) 1, 'c', (short) 2, 3, 4L, 5f, 6d, "o"));
        show("widened", () -> all.invoke(null, false, (byte) 1, 'c', (byte) 2, 'd', 'e', 1L << 40, 7f, null));
        show("narrowed", () -> all.invoke(null, true, 1, 'c', (short) 2, 3, 4L, 5f, 6d, "o"));
        show("null", () -> all.invoke(null, null, (byte) 1, 'c', (short) 2, 3, 4L, 5f, 6d, "o"));
        show("no box", () -> all.invoke(null, "true", (byte) 1, 'c', (short) 2, 3, 4L, 5f, 6d, "o"));
        show("few", () -> all.invoke(null, true));
        show("wrong class", () -> method(TestReflectiveCalls.class, "fails").invoke(null, 5));
        return 1;
    }

    public static int testSelection() {
        show("default", () -> method(Shape.class, "name").invoke(new Square()));
        show("overridden default", () -> method(Shape.class, "name").invoke(new Named()));
        show("interface", () -> method(Shape.class, "sides").invoke(new Named()));
        show("private", () -> method(Base.class, "who").invoke(new Derived()));
        show("virtual", () -> method(Base.class, "open").invoke(new Derived()));
        show("null receiver", () -> method(Base.class, "open").invoke(null));
        show("other receiver", () -> method(Base.class, "open").invoke("text"));
        show("array", () -> Object.class.getMethod("getClass").invoke((Object) new int[0]));
        return 1;
    }

    public static int testExceptions() {
        show("thrown", () -> method(TestReflectiveCalls.class, "fails").invoke(null, "why"));
        show("abstract", () -> Unmade.class.getDeclaredConstructor().newInstance());
        show("initializer", () -> method(Broken.class, "run").invoke(null));
        show("initializer again", () -> Broken.class.getDeclaredConstructor().newInstance());
        return 1;
    }

    public static int testSignaturePolymorphic() throws Exception {
        MethodHandle handle = MethodHandles.constant(String.class, "x");
        for (String name : new String[] {"invoke", "invokeExact"})
            show(name, () -> MethodHandle.class.getMethod(name, Object[].class).invoke(handle, (Object) new Object[0]));
        VarHandle elements = MethodHandles.arrayElementVarHandle(int[].class);
        for (String name : new String[] {"get", "set", "compareAndSet"})
            show(name, () -> VarHandle.class.getMethod(name, Object[].class).invoke(elements, (Object) new Object[0]));
        return 1;
    }

    static class Marked { @Deprecated public void m() { } }

    public static int testSharedAnnotations() throws Exception {
        Method first = Marked.class.getDeclaredMethod("m"), second = Marked.class.getDeclaredMethod("m");
        System.out.println(first != second);
        System.out.println(first.getAnnotation(Deprecated.class) == second.getAnnotation(Deprecated.class));
        return 1;
    }

    /** A class of java.util that isn't public. */
    public static int testAccess() throws Exception {
        Class<?> hidden = Class.forName("java.util.Collections$EmptyList");
        show("class that isn't public", () -> hidden.getMethod("size").invoke(java.util.Collections.emptyList()));
        show("its interface", () -> java.util.List.class.getMethod("size").invoke(java.util.Collections.emptyList()));
        return 1;
    }

    public static void main(String[] args) throws Exception {
        testResults(); testArguments(); testSelection(); testExceptions(); testSignaturePolymorphic(); testSharedAnnotations(); testAccess();
    }
}
