import java.lang.reflect.*;
import java.lang.invoke.*;

/**
 * Test the full MH chain that Field.set uses internally.
 * This exercises the FieldAccessor's asType-adapted setter pattern.
 */
public class TestSlotMHChain {
    public String name;
    public int count;

    // Test 1: Create a FieldAccessor-style adapted MH and invoke it twice
    public static int testAdaptedSetterTwice() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle rawSetter = lookup.findSetter(TestSlotMHChain.class, "name", String.class);

            // Adapt exactly like FieldAccessor does: (Object, Object) -> void
            MethodHandle adapted = rawSetter.asType(MethodType.methodType(void.class, Object.class, Object.class));

            TestSlotMHChain obj1 = new TestSlotMHChain();
            adapted.invokeExact((Object) obj1, (Object) "first");
            if (!"first".equals(obj1.name)) return -1;

            TestSlotMHChain obj2 = new TestSlotMHChain();
            adapted.invokeExact((Object) obj2, (Object) "second");
            if (!"second".equals(obj2.name)) return -2;

            TestSlotMHChain obj3 = new TestSlotMHChain();
            adapted.invokeExact((Object) obj3, (Object) "third");
            if (!"third".equals(obj3.name)) return -3;
            return 1;
        } catch (Throwable t) {
            System.out.println("testAdaptedSetterTwice: " + t);
            return -99;
        }
    }

    // Test 2: Multiple adapted setters (String and int)
    public static int testMultipleAdaptedSetters() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle nameSetter = lookup.findSetter(TestSlotMHChain.class, "name", String.class)
                .asType(MethodType.methodType(void.class, Object.class, Object.class));
            MethodHandle countSetter = lookup.findSetter(TestSlotMHChain.class, "count", int.class)
                .asType(MethodType.methodType(void.class, Object.class, Object.class));

            for (int i = 0; i < 3; i++) {
                TestSlotMHChain obj = new TestSlotMHChain();
                nameSetter.invokeExact((Object) obj, (Object) ("n" + i));
                countSetter.invokeExact((Object) obj, (Object) Integer.valueOf(i * 10));
                if (!("n" + i).equals(obj.name)) return -(i * 10 + 1);
                if (obj.count != i * 10) return -(i * 10 + 2);
            }
            return 1;
        } catch (Throwable t) {
            System.out.println("testMultipleAdaptedSetters: " + t);
            return -99;
        }
    }

    // Test 3: Simulate the PluginBuilder pattern — Method.invoke (factory) then adapted setter
    public static int testFactoryThenAdaptedSetter() {
        try {
            // Step 1: invoke a factory method via reflection (like QueueLogAppender)
            Method factory = TestSlotMHChain.class.getDeclaredMethod("create", String.class, int.class);
            factory.setAccessible(true);
            Object created = factory.invoke(null, "factory", 99);
            if (created == null) return -10;

            // Step 2: create adapted setter and use it (like PluginBuilder.injectFields)
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle setter = lookup.findSetter(TestSlotMHChain.class, "name", String.class)
                .asType(MethodType.methodType(void.class, Object.class, Object.class));

            TestSlotMHChain obj = new TestSlotMHChain();
            setter.invokeExact((Object) obj, (Object) "injected");
            if (!"injected".equals(obj.name)) return -1;

            // Step 3: invoke factory again then use setter again
            factory.invoke(null, "factory2", 77);

            TestSlotMHChain obj2 = new TestSlotMHChain();
            setter.invokeExact((Object) obj2, (Object) "injected2");
            if (!"injected2".equals(obj2.name)) return -2;
            return 1;
        } catch (Throwable t) {
            System.out.println("testFactoryThenAdaptedSetter: " + t);
            return -99;
        }
    }

    public static TestSlotMHChain create(String name, int count) {
        TestSlotMHChain obj = new TestSlotMHChain();
        obj.name = name;
        obj.count = count;
        return obj;
    }
}
