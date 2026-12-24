import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/** Field setters of each kind through DirectMethodHandle$Holder, exact and adapted. 1 = passed. */
public class TestHolderDispatch {
    static class Box {
        int i = -1;
        long l = -2;
        double d = -3;
        String s = "";
        long after = 77;
    }

    static MethodHandle setter(String name, Class<?> type) throws Throwable {
        return MethodHandles.lookup().findSetter(Box.class, name, type);
    }

    static int testIntFieldSetter() throws Throwable {
        Box box = new Box();
        MethodHandle set = setter("i", int.class);
        for (int v : new int[]{42, 0, Integer.MIN_VALUE, Integer.MAX_VALUE}) {
            set.invokeExact(box, v);
            if (box.i != v || box.l != -2 || box.after != 77) return 0;
        }
        return 1;
    }

    static int testLongFieldSetter() throws Throwable {
        Box box = new Box();
        MethodHandle set = setter("l", long.class);
        for (long v : new long[]{0x123456789abcdefL, -1L, Long.MIN_VALUE}) {
            set.invokeExact(box, v);
            if (box.l != v || box.i != -1 || box.after != 77) return 0;
        }
        return 1;
    }

    /** As a reflective accessor calls it: (Object, Object)void. */
    static int testIntFieldSetterAdapted() throws Throwable {
        Box box = new Box();
        MethodHandle set = setter("i", int.class).asType(MethodType.methodType(void.class, Object.class, Object.class));
        set.invokeExact((Object) box, (Object) Integer.valueOf(1234));
        if (box.i != 1234) return 0;
        set.invokeExact((Object) box, (Object) Short.valueOf((short) -5));
        if (box.i != -5) return 0;
        try {
            set.invokeExact((Object) box, (Object) "no number");
            return 0;
        } catch (ClassCastException expected) { }
        try {
            set.invokeExact((Object) box, (Object) null);
            return 0;
        } catch (NullPointerException expected) { }
        return box.i == -5 ? 1 : 0;
    }

    static int testMixedFieldSetters() throws Throwable {
        Box box = new Box();
        MethodHandle i = setter("i", int.class), l = setter("l", long.class);
        MethodHandle d = setter("d", double.class), s = setter("s", String.class);
        for (int k = 0; k < 100; k++) {
            i.invokeExact(box, k);
            l.invokeExact(box, k * 0x100000001L);
            d.invokeExact(box, k + 0.5);
            s.invokeExact(box, "s" + k);
            if (box.i != k || box.l != k * 0x100000001L || box.d != k + 0.5 || !box.s.equals("s" + k)) return 0;
        }
        return box.after == 77 ? 1 : 0;
    }

    public static void main(String[] args) throws Throwable {
        System.out.println(testIntFieldSetter() + " " + testLongFieldSetter() + " "
            + testIntFieldSetterAdapted() + " " + testMixedFieldSetters());
    }
}
