import java.io.InputStream;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.List;

/** Class data of hidden classes: directly, and as the constants of LambdaForms. 1 = passed. */
public class TestClassData {
    /** Defined again as a hidden class, with class data. */
    static class Template {
        static final Object DATA = data();

        static Object data() {
            try {
                return MethodHandles.classData(MethodHandles.lookup(), "_", Object.class);
            } catch (IllegalAccessException e) {
                throw new IllegalStateException(e);
            }
        }

        static Object get() { return DATA; }
    }

    static class Box {
        int i;
        String s;
    }

    static int testClassDataRoundtrip() throws Throwable {
        byte[] bytes;
        try (InputStream in = TestClassData.class.getResourceAsStream("TestClassData$Template.class")) {
            bytes = in.readAllBytes();
        }
        Object first = List.of("first"), second = new int[]{2};
        for (Object data : new Object[]{first, second}) {
            MethodHandles.Lookup hidden = MethodHandles.lookup().defineHiddenClassWithClassData(bytes, data, true);
            if (!hidden.lookupClass().isHidden()) return 0;
            MethodHandle get = hidden.findStatic(hidden.lookupClass(), "get", MethodType.methodType(Object.class));
            if ((Object) get.invokeExact() != data) return 0;
        }
        return 1;
    }

    static String join(String a, Object b) { return a + b; }
    static int add(int a, int b) { return a + b; }

    /** Two adapted handles of the same shape: each has its own constants. */
    static int testTwoAdaptedMHs() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle join = lookup.findStatic(TestClassData.class, "join",
            MethodType.methodType(String.class, String.class, Object.class));
        MethodHandle add = lookup.findStatic(TestClassData.class, "add",
            MethodType.methodType(int.class, int.class, int.class));
        MethodType erased = MethodType.methodType(Object.class, Object.class, Object.class);
        MethodHandle a = join.asType(erased), b = add.asType(erased);
        for (int k = 0; k < 200; k++) {
            Object x = a.invokeExact((Object) "k", (Object) Integer.valueOf(k));
            Object y = b.invokeExact((Object) Integer.valueOf(k), (Object) Integer.valueOf(1));
            if (!x.equals("k" + k) || !y.equals(k + 1)) return 0;
        }
        return 1;
    }

    static int testFieldSetterClassData() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType erased = MethodType.methodType(void.class, Object.class, Object.class);
        MethodHandle i = lookup.findSetter(Box.class, "i", int.class).asType(erased);
        MethodHandle s = lookup.findSetter(Box.class, "s", String.class).asType(erased);
        Box box = new Box();
        for (int k = 0; k < 200; k++) {
            i.invokeExact((Object) box, (Object) Integer.valueOf(k));
            s.invokeExact((Object) box, (Object) ("s" + k));
            if (box.i != k || !box.s.equals("s" + k)) return 0;
        }
        return 1;
    }

    public static void main(String[] args) throws Throwable {
        System.out.println(testClassDataRoundtrip() + " " + testTwoAdaptedMHs() + " " + testFieldSetterClassData());
    }
}
