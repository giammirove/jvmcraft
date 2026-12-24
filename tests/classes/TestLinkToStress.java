import java.lang.invoke.*;

/**
 * Stress test for linkTo dispatch paths.
 * Uses int values 0-200 which may collide with heap object refs.
 * Exercises: linkToStatic, linkToVirtual, linkToSpecial, field access via MH.
 */
public class TestLinkToStress {

    // --- linkToStatic via StringConcat (invokedynamic → DMH$Holder.invokeStatic) ---
    public static int testConcatStatic() {
        int failures = 0;
        for (int i = 0; i < 200; i++) {
            String s = "v" + i;
            int expectedLen = (i < 10) ? 2 : ((i < 100) ? 3 : 4);
            if (s.length() != expectedLen) {
                failures++;
            }
        }
        return failures;
    }

    // --- linkToStatic via MethodHandle.invokeExact on a static method ---
    static int staticAdd(int a, int b) { return a + b; }

    public static int testStaticMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle mh = lookup.findStatic(TestLinkToStress.class, "staticAdd",
                MethodType.methodType(int.class, int.class, int.class));
            for (int i = 0; i < 200; i++) {
                int result = (int) mh.invokeExact(i, 1);
                if (result != i + 1) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- linkToVirtual via MethodHandle on a virtual method ---
    int virtualValue;
    TestLinkToStress(int v) { this.virtualValue = v; }

    int getVirtualValue() { return virtualValue; }

    public static int testVirtualMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle mh = lookup.findVirtual(TestLinkToStress.class, "getVirtualValue",
                MethodType.methodType(int.class));
            for (int i = 0; i < 200; i++) {
                TestLinkToStress obj = new TestLinkToStress(i);
                int result = (int) mh.invokeExact(obj);
                if (result != i) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- Field get/set via MethodHandle (tests REF_GET_FIELD / REF_PUT_FIELD) ---
    int fieldVal;

    public static int testFieldMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle getter = lookup.findGetter(TestLinkToStress.class, "fieldVal", int.class);
            MethodHandle setter = lookup.findSetter(TestLinkToStress.class, "fieldVal", int.class);
            TestLinkToStress obj = new TestLinkToStress(0);
            for (int i = 0; i < 200; i++) {
                setter.invokeExact(obj, i);
                int result = (int) getter.invokeExact(obj);
                if (result != i) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- Static field get/set via MethodHandle (tests REF_GET_STATIC / REF_PUT_STATIC) ---
    static int staticFieldVal;

    public static int testStaticFieldMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle getter = lookup.findStaticGetter(TestLinkToStress.class, "staticFieldVal", int.class);
            MethodHandle setter = lookup.findStaticSetter(TestLinkToStress.class, "staticFieldVal", int.class);
            for (int i = 0; i < 200; i++) {
                setter.invokeExact(i);
                int result = (int) getter.invokeExact();
                if (result != i) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- Multiple primitive types through linkToStatic ---
    static long staticLong(long a, int b) { return a + b; }
    static double staticDouble(double a, int b) { return a + b; }
    static float staticFloat(float a, int b) { return a + b; }
    static boolean staticBool(int v) { return v > 100; }

    public static int testMixedPrimitives() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle mhLong = lookup.findStatic(TestLinkToStress.class, "staticLong",
                MethodType.methodType(long.class, long.class, int.class));
            MethodHandle mhDouble = lookup.findStatic(TestLinkToStress.class, "staticDouble",
                MethodType.methodType(double.class, double.class, int.class));
            MethodHandle mhFloat = lookup.findStatic(TestLinkToStress.class, "staticFloat",
                MethodType.methodType(float.class, float.class, int.class));
            MethodHandle mhBool = lookup.findStatic(TestLinkToStress.class, "staticBool",
                MethodType.methodType(boolean.class, int.class));

            for (int i = 0; i < 200; i++) {
                long lr = (long) mhLong.invokeExact((long) i, i);
                if (lr != (long)(i + i)) failures++;

                double dr = (double) mhDouble.invokeExact((double) i, i);
                if (dr != (double)(i + i)) failures++;

                float fr = (float) mhFloat.invokeExact((float) i, i);
                if (fr != (float)(i + i)) failures++;

                boolean br = (boolean) mhBool.invokeExact(i);
                if (br != (i > 100)) failures++;
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- Interface dispatch via MethodHandle (linkToInterface) ---
    interface Adder { int add(int x); }
    static class AdderImpl implements Adder {
        int base;
        AdderImpl(int b) { this.base = b; }
        public int add(int x) { return base + x; }
    }

    public static int testInterfaceMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle mh = lookup.findVirtual(Adder.class, "add",
                MethodType.methodType(int.class, int.class));
            for (int i = 0; i < 200; i++) {
                Adder a = new AdderImpl(i);
                int result = (int) mh.invoke(a, i);
                if (result != i + i) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }

    // --- Bound MethodHandle (BoundMethodHandle with captured int) ---
    static int addCapture(int captured, int arg) { return captured + arg; }

    public static int testBoundMH() {
        int failures = 0;
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle base = lookup.findStatic(TestLinkToStress.class, "addCapture",
                MethodType.methodType(int.class, int.class, int.class));
            for (int i = 0; i < 200; i++) {
                MethodHandle bound = MethodHandles.insertArguments(base, 0, i);
                int result = (int) bound.invokeExact(10);
                if (result != i + 10) {
                    failures++;
                }
            }
        } catch (Throwable t) {
            return -1;
        }
        return failures;
    }
}
