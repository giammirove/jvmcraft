import java.lang.invoke.*;

/**
 * Test linkToVirtual/linkToStatic/linkToInterface dispatch paths.
 * These are the low-level MH intrinsics that the JIT uses for polymorphic dispatch.
 * We exercise them via various MH patterns that compile to these internally.
 */
public class TestSlotMHLinkTo {

    // === Helper classes for virtual/interface dispatch ===
    interface Greeter { String greet(String name); }
    static class FormalGreeter implements Greeter {
        public String greet(String name) { return "Hello, " + name; }
    }
    static class CasualGreeter implements Greeter {
        public String greet(String name) { return "Hey " + name + "!"; }
    }
    static class Counter {
        int count = 0;
        void increment() { count++; }
        int getCount() { return count; }
    }

    // Test 1: Virtual method dispatch via MH (exercises linkToVirtual path)
    public static int testVirtualDispatch() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle greetMH = l.findVirtual(Greeter.class, "greet",
                MethodType.methodType(String.class, String.class));

            Greeter formal = new FormalGreeter();
            Greeter casual = new CasualGreeter();

            // Same MH, different receivers — tests polymorphic dispatch
            String r1 = (String) greetMH.invoke(formal, "World");
            if (!"Hello, World".equals(r1)) return -1;

            String r2 = (String) greetMH.invoke(casual, "World");
            if (!"Hey World!".equals(r2)) return -2;

            // Again to verify stability
            r1 = (String) greetMH.invoke(formal, "JVM");
            if (!"Hello, JVM".equals(r1)) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testVirtualDispatch: " + t);
            return -99;
        }
    }

    // Test 2: Interface dispatch via MH (exercises linkToInterface path)
    public static int testInterfaceDispatch() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle greetMH = l.findVirtual(Greeter.class, "greet",
                MethodType.methodType(String.class, String.class));

            // Use different implementations via interface type
            Greeter[] greeters = { new FormalGreeter(), new CasualGreeter(), new FormalGreeter() };
            String[] expected = { "Hello, X", "Hey X!", "Hello, X" };

            for (int i = 0; i < greeters.length; i++) {
                String result = (String) greetMH.invoke(greeters[i], "X");
                if (!expected[i].equals(result)) return -(i + 1);
            }
            return 1;
        } catch (Throwable t) {
            System.out.println("testInterfaceDispatch: " + t);
            return -99;
        }
    }

    // Test 3: Static method dispatch via MH (exercises linkToStatic)
    public static int testStaticDispatch() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle addMH = l.findStatic(TestSlotMHLinkTo.class, "add",
                MethodType.methodType(int.class, int.class, int.class));
            MethodHandle mulMH = l.findStatic(TestSlotMHLinkTo.class, "mul",
                MethodType.methodType(int.class, int.class, int.class));

            int r1 = (int) addMH.invokeExact(3, 4);
            if (r1 != 7) return -1;

            int r2 = (int) mulMH.invokeExact(3, 4);
            if (r2 != 12) return -2;

            // Repeated calls
            for (int i = 0; i < 5; i++) {
                if ((int) addMH.invokeExact(i, i) != i * 2) return -(10 + i);
            }
            return 1;
        } catch (Throwable t) {
            System.out.println("testStaticDispatch: " + t);
            return -99;
        }
    }

    // Test 4: BoundMethodHandle — bind a receiver to a virtual MH
    public static int testBoundReceiver() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle incrMH = l.findVirtual(Counter.class, "increment",
                MethodType.methodType(void.class));
            MethodHandle getMH = l.findVirtual(Counter.class, "getCount",
                MethodType.methodType(int.class));

            Counter c = new Counter();
            // Bind receiver — creates BoundMethodHandle$Species_L
            MethodHandle boundIncr = incrMH.bindTo(c);
            MethodHandle boundGet = getMH.bindTo(c);

            boundIncr.invokeExact();
            boundIncr.invokeExact();
            boundIncr.invokeExact();

            int count = (int) boundGet.invokeExact();
            if (count != 3) return -1;

            // Bind a different receiver
            Counter c2 = new Counter();
            MethodHandle bound2 = incrMH.bindTo(c2);
            bound2.invokeExact();
            if ((int) getMH.invoke(c2) != 1) return -2;
            if ((int) boundGet.invokeExact() != 3) return -3; // original unchanged

            return 1;
        } catch (Throwable t) {
            System.out.println("testBoundReceiver: " + t);
            return -99;
        }
    }

    // Test 5: BoundMethodHandle with multiple bound args (Species_LL)
    public static int testBoundMultipleArgs() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle concatMH = l.findStatic(TestSlotMHLinkTo.class, "concat3",
                MethodType.methodType(String.class, String.class, String.class, String.class));

            // Bind first two args → Species_LL
            MethodHandle bound = MethodHandles.insertArguments(concatMH, 0, "A", "B");
            String r1 = (String) bound.invokeExact("C");
            if (!"A-B-C".equals(r1)) return -1;

            String r2 = (String) bound.invokeExact("D");
            if (!"A-B-D".equals(r2)) return -2;

            // Different bindings
            MethodHandle bound2 = MethodHandles.insertArguments(concatMH, 0, "X", "Y");
            String r3 = (String) bound2.invokeExact("Z");
            if (!"X-Y-Z".equals(r3)) return -3;

            // Verify first binding still works
            if (!"A-B-E".equals((String) bound.invokeExact("E"))) return -4;
            return 1;
        } catch (Throwable t) {
            System.out.println("testBoundMultipleArgs: " + t);
            return -99;
        }
    }

    // Test 6: MH with return value adaptation (exercises asType adapter chain)
    public static int testReturnAdaptation() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle intMH = l.findStatic(TestSlotMHLinkTo.class, "add",
                MethodType.methodType(int.class, int.class, int.class));

            // Adapt int return to Object (boxing)
            MethodHandle boxed = intMH.asType(MethodType.methodType(Object.class, int.class, int.class));
            Object r = boxed.invokeExact(10, 20);
            if (!Integer.valueOf(30).equals(r)) return -1;

            // Adapt again with different args
            r = boxed.invokeExact(5, 7);
            if (!Integer.valueOf(12).equals(r)) return -2;

            // Adapt int args from Object (unboxing)
            MethodHandle unboxed = intMH.asType(MethodType.methodType(int.class, Object.class, Object.class));
            int v = (int) unboxed.invokeExact((Object) Integer.valueOf(3), (Object) Integer.valueOf(8));
            if (v != 11) return -3;

            return 1;
        } catch (Throwable t) {
            System.out.println("testReturnAdaptation: " + t);
            return -99;
        }
    }

    // Helper methods
    public static int add(int a, int b) { return a + b; }
    public static int mul(int a, int b) { return a * b; }
    public static String concat3(String a, String b, String c) { return a + "-" + b + "-" + c; }

    public static void main(String[] args) {
        System.out.println("virtual: " + testVirtualDispatch());
        System.out.println("interface: " + testInterfaceDispatch());
        System.out.println("static: " + testStaticDispatch());
        System.out.println("bound: " + testBoundReceiver());
        System.out.println("boundMulti: " + testBoundMultipleArgs());
        System.out.println("returnAdapt: " + testReturnAdaptation());
    }
}
