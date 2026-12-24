import java.lang.invoke.*;
import java.util.*;

/**
 * Adapted from OpenJDK test/jdk/java/lang/invoke/lambda/LambdaReturn.java
 * Tests LambdaMetafactory.altMetafactory with bridge methods.
 * This is the mechanism Minecraft uses for codec factories.
 */
public class TestSlotLambdaMetafactory {

    interface I {
        void m();
    }

    static void hereV() {}
    static String hereS() { return "hi"; }

    private static MethodType mt(Class<?> k) { return MethodType.methodType(k); }

    // --- Test 1: altMetafactory with valid bridge ---
    public static int testAltMetafactoryBridge() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle hS = l.findStatic(TestSlotLambdaMetafactory.class, "hereS", mt(String.class));
        MethodType mti = MethodType.methodType(I.class);

        // This should fail: String return not compatible with void interface
        try {
            LambdaMetafactory.altMetafactory(l, "m", mti,
                mt(void.class), hS, mt(String.class),
                LambdaMetafactory.FLAG_BRIDGES, 1, mt(void.class));
            return -1; // should have thrown
        } catch (LambdaConversionException e) {
            // expected
        }
        return 1;
    }

    // --- Test 2: Standard metafactory with Runnable ---
    public static int testRunnableMetafactory() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle hV = l.findStatic(TestSlotLambdaMetafactory.class, "hereV", mt(void.class));
        MethodType mti = MethodType.methodType(Runnable.class);

        CallSite cs = LambdaMetafactory.metafactory(l, "run", mti,
            mt(void.class), hV, mt(void.class));
        Runnable r = (Runnable) cs.dynamicInvoker().invoke();
        r.run(); // should not throw
        return 1;
    }

    // --- Test 3: Metafactory with Supplier<String> ---
    interface StringSupplier {
        String get();
    }

    static String supply() { return "supplied"; }

    public static int testSupplierMetafactory() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle h = l.findStatic(TestSlotLambdaMetafactory.class, "supply",
            MethodType.methodType(String.class));
        MethodType mti = MethodType.methodType(StringSupplier.class);

        // samMethodType must match the interface's actual method descriptor.
        // StringSupplier.get() returns String, so samMethodType = ()String.
        CallSite cs = LambdaMetafactory.metafactory(l, "get", mti,
            MethodType.methodType(String.class), h, MethodType.methodType(String.class));
        StringSupplier s = (StringSupplier) cs.dynamicInvoker().invoke();
        if (!"supplied".equals(s.get())) return -1;
        return 1;
    }

    // --- Test 4: Metafactory with captured arg ---
    interface IntFunction {
        int apply(int x);
    }

    static int addN(int n, int x) { return n + x; }

    public static int testCapturedArgMetafactory() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle h = l.findStatic(TestSlotLambdaMetafactory.class, "addN",
            MethodType.methodType(int.class, int.class, int.class));
        MethodType mti = MethodType.methodType(IntFunction.class, int.class);

        CallSite cs = LambdaMetafactory.metafactory(l, "apply", mti,
            MethodType.methodType(int.class, int.class), h,
            MethodType.methodType(int.class, int.class));
        IntFunction add10 = (IntFunction) cs.dynamicInvoker().invoke(10);
        if (add10.apply(5) != 15) return -1;
        if (add10.apply(-3) != 7) return -2;

        IntFunction add100 = (IntFunction) cs.dynamicInvoker().invoke(100);
        if (add100.apply(1) != 101) return -3;
        return 1;
    }

    // --- Test 5: altMetafactory with bridge (Object -> String) ---
    interface GenericSupplier<T> {
        T get();
    }

    interface TypedSupplier extends GenericSupplier<String> {
        String get();
    }

    static String makeString() { return "bridged"; }

    public static int testBridgeMetafactory() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle h = l.findStatic(TestSlotLambdaMetafactory.class, "makeString",
            MethodType.methodType(String.class));
        MethodType mti = MethodType.methodType(TypedSupplier.class);

        // altMetafactory: SAM is get()String, impl returns String, bridge is get()Object
        CallSite cs = LambdaMetafactory.altMetafactory(l, "get", mti,
            MethodType.methodType(String.class), h, MethodType.methodType(String.class),
            LambdaMetafactory.FLAG_BRIDGES, 1, MethodType.methodType(Object.class));
        TypedSupplier ts = (TypedSupplier) cs.dynamicInvoker().invoke();
        if (!"bridged".equals(ts.get())) return -1;
        // Call through the bridge (Object return)
        GenericSupplier<String> gs = ts;
        if (!"bridged".equals(gs.get())) return -2;
        return 1;
    }

    // --- Test 6: Metafactory with Function (box/unbox) ---
    interface IntToObj {
        Object apply(int x);
    }

    static Integer boxIt(int x) { return x; }

    public static int testBoxingMetafactory() throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        MethodHandle h = l.findStatic(TestSlotLambdaMetafactory.class, "boxIt",
            MethodType.methodType(Integer.class, int.class));
        MethodType mti = MethodType.methodType(IntToObj.class);

        CallSite cs = LambdaMetafactory.metafactory(l, "apply", mti,
            MethodType.methodType(Object.class, int.class), h,
            MethodType.methodType(Integer.class, int.class));
        IntToObj f = (IntToObj) cs.dynamicInvoker().invoke();
        Object result = f.apply(42);
        if (!(result instanceof Integer)) return -1;
        if ((Integer) result != 42) return -2;
        return 1;
    }

    public static void main(String[] args) throws Throwable {
        System.out.println("testAltMetafactoryBridge: " + testAltMetafactoryBridge());
        System.out.println("testRunnableMetafactory: " + testRunnableMetafactory());
        System.out.println("testSupplierMetafactory: " + testSupplierMetafactory());
        System.out.println("testCapturedArgMetafactory: " + testCapturedArgMetafactory());
        System.out.println("testBridgeMetafactory: " + testBridgeMetafactory());
        System.out.println("testBoxingMetafactory: " + testBoxingMetafactory());
    }
}
