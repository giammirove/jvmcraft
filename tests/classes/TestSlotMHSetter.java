import java.lang.invoke.*;

/**
 * Test MethodHandle-based field setting — exercises the exact MH chain
 * that the FieldAccessor uses internally (setter.invokeExact).
 */
public class TestSlotMHSetter {
    String name;
    int value;
    Object ref;

    // Test 1: Direct MH setter invocation
    public static int testDirectMHSet() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle setter = lookup.findSetter(TestSlotMHSetter.class, "name", String.class);

            TestSlotMHSetter obj = new TestSlotMHSetter();
            setter.invoke(obj, "hello");
            if (!"hello".equals(obj.name)) return -1;
            return 1;
        } catch (Throwable t) {
            System.out.println("testDirectMHSet: " + t);
            return -99;
        }
    }

    // Test 2: MH setter invoked twice (same handle, different objects)
    public static int testMHSetTwice() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle setter = lookup.findSetter(TestSlotMHSetter.class, "name", String.class);

            TestSlotMHSetter obj1 = new TestSlotMHSetter();
            setter.invoke(obj1, "first");
            if (!"first".equals(obj1.name)) return -1;

            TestSlotMHSetter obj2 = new TestSlotMHSetter();
            setter.invoke(obj2, "second");
            if (!"second".equals(obj2.name)) return -2;

            // Verify first wasn't corrupted
            if (!"first".equals(obj1.name)) return -3;
            return 1;
        } catch (Throwable t) {
            System.out.println("testMHSetTwice: " + t);
            return -99;
        }
    }

    // Test 3: Multiple different setters
    public static int testMultipleSetters() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle nameSetter = lookup.findSetter(TestSlotMHSetter.class, "name", String.class);
            MethodHandle valueSetter = lookup.findSetter(TestSlotMHSetter.class, "value", int.class);
            MethodHandle refSetter = lookup.findSetter(TestSlotMHSetter.class, "ref", Object.class);

            TestSlotMHSetter obj = new TestSlotMHSetter();
            nameSetter.invoke(obj, "test");
            valueSetter.invoke(obj, 42);
            refSetter.invoke(obj, "data");

            if (!"test".equals(obj.name)) return -1;
            if (obj.value != 42) return -2;
            if (!"data".equals(obj.ref)) return -3;
            return 1;
        } catch (Throwable t) {
            System.out.println("testMultipleSetters: " + t);
            return -99;
        }
    }

    // Test 4: MH getter then setter (exercises different MH types on same field)
    public static int testGetterThenSetter() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle getter = lookup.findGetter(TestSlotMHSetter.class, "name", String.class);
            MethodHandle setter = lookup.findSetter(TestSlotMHSetter.class, "name", String.class);

            TestSlotMHSetter obj = new TestSlotMHSetter();
            obj.name = "initial";

            String got = (String) getter.invoke(obj);
            if (!"initial".equals(got)) return -1;

            setter.invoke(obj, "modified");
            got = (String) getter.invoke(obj);
            if (!"modified".equals(got)) return -2;
            return 1;
        } catch (Throwable t) {
            System.out.println("testGetterThenSetter: " + t);
            return -99;
        }
    }

    // Test 5: asType-adapted setter (the exact pattern that triggers Holder dispatch)
    public static int testAsTypeSetter() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MethodHandle setter = lookup.findSetter(TestSlotMHSetter.class, "name", String.class);

            // Adapt to generic (Object, Object)void type
            MethodHandle generic = setter.asType(MethodType.methodType(void.class, Object.class, Object.class));

            TestSlotMHSetter obj = new TestSlotMHSetter();
            generic.invoke(obj, "adapted");
            if (!"adapted".equals(obj.name)) return -1;

            // Invoke again on different object
            TestSlotMHSetter obj2 = new TestSlotMHSetter();
            generic.invoke(obj2, "second");
            if (!"second".equals(obj2.name)) return -2;
            return 1;
        } catch (Throwable t) {
            System.out.println("testAsTypeSetter: " + t);
            return -99;
        }
    }
}
