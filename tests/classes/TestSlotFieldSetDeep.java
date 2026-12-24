import java.lang.reflect.*;

/**
 * Deep Field.set tests that exercise the Holder dispatch path with
 * Unsafe.putObject — the exact path where args mismatch causes stack corruption.
 * This triggers when: Method.invoke (via factory) runs first, then Field.set
 * goes through an asType-adapted setter MH whose LambdaForm dispatches to
 * DirectMethodHandle$Holder.invokeStatic with a different arity than the
 * invokeBasic call site.
 */
public class TestSlotFieldSetDeep {
    String name;
    int count;
    boolean active;
    Object data;

    // Test 1: getDeclaredFields + setAccessible + set on ALL fields, TWICE (same Field objects)
    public static int testFieldSetReuseAccessor() {
        try {
            Field[] fields = TestSlotFieldSetDeep.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);

            // First object
            TestSlotFieldSetDeep obj1 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj1, "A");
                else if (f.getType() == int.class) f.set(obj1, Integer.valueOf(1));
                else if (f.getType() == boolean.class) f.set(obj1, Boolean.TRUE);
                else if (f.getType() == Object.class) f.set(obj1, "obj1data");
            }

            // Second object (SAME Field objects → reuses cached FieldAccessor)
            TestSlotFieldSetDeep obj2 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj2, "B");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(2));
                else if (f.getType() == boolean.class) f.set(obj2, Boolean.FALSE);
                else if (f.getType() == Object.class) f.set(obj2, "obj2data");
            }

            // Third object
            TestSlotFieldSetDeep obj3 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj3, "C");
                else if (f.getType() == int.class) f.set(obj3, Integer.valueOf(3));
                else if (f.getType() == boolean.class) f.set(obj3, Boolean.TRUE);
                else if (f.getType() == Object.class) f.set(obj3, "obj3data");
            }

            if (!"A".equals(obj1.name)) return -1;
            if (obj1.count != 1) return -2;
            if (!obj1.active) return -3;
            if (!"B".equals(obj2.name)) return -4;
            if (obj2.count != 2) return -5;
            if (obj2.active) return -6;
            if (!"C".equals(obj3.name)) return -7;
            if (obj3.count != 3) return -8;
            if (!"obj3data".equals(obj3.data)) return -9;
            return 1;
        } catch (Exception e) {
            System.out.println("testFieldSetReuseAccessor: " + e);
            return -99;
        }
    }

    // Test 2: Method.invoke (static factory) then Field.set three times
    public static int testFactoryThenTripleFieldSet() {
        try {
            Method factory = TestSlotFieldSetDeep.class.getDeclaredMethod("create", String.class, int.class);
            factory.setAccessible(true);

            // Call factory via reflection
            Object created = factory.invoke(null, "fromFactory", 42);
            if (created == null) return -10;
            if (!"fromFactory".equals(((TestSlotFieldSetDeep)created).name)) return -11;

            // Now do Field.set three times
            Field[] fields = TestSlotFieldSetDeep.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);

            for (int round = 1; round <= 3; round++) {
                TestSlotFieldSetDeep obj = new TestSlotFieldSetDeep();
                for (Field f : fields) {
                    if (f.getType() == String.class) f.set(obj, "round" + round);
                    else if (f.getType() == int.class) f.set(obj, Integer.valueOf(round * 10));
                    else if (f.getType() == boolean.class) f.set(obj, round % 2 == 0);
                    else if (f.getType() == Object.class) f.set(obj, Integer.valueOf(round));
                }
                if (!("round" + round).equals(obj.name)) return -(round * 100 + 1);
                if (obj.count != round * 10) return -(round * 100 + 2);
            }
            return 1;
        } catch (Exception e) {
            System.out.println("testFactoryThenTripleFieldSet: " + e);
            return -99;
        }
    }

    // Test 3: Interleaved Method.invoke and Field.set (closest to PluginBuilder pattern)
    public static int testInterleavedInvokeAndSet() {
        try {
            Method factory = TestSlotFieldSetDeep.class.getDeclaredMethod("create", String.class, int.class);
            factory.setAccessible(true);
            Field[] fields = TestSlotFieldSetDeep.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);

            // Round 1: invoke then set
            factory.invoke(null, "inv1", 1);
            TestSlotFieldSetDeep obj1 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj1, "set1");
                else if (f.getType() == int.class) f.set(obj1, Integer.valueOf(100));
            }

            // Round 2: invoke then set (tests accessor reuse after second Method.invoke)
            factory.invoke(null, "inv2", 2);
            TestSlotFieldSetDeep obj2 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj2, "set2");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(200));
            }

            // Round 3: invoke then set
            factory.invoke(null, "inv3", 3);
            TestSlotFieldSetDeep obj3 = new TestSlotFieldSetDeep();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj3, "set3");
                else if (f.getType() == int.class) f.set(obj3, Integer.valueOf(300));
            }

            if (!"set1".equals(obj1.name)) return -1;
            if (obj1.count != 100) return -2;
            if (!"set2".equals(obj2.name)) return -3;
            if (obj2.count != 200) return -4;
            if (!"set3".equals(obj3.name)) return -5;
            if (obj3.count != 300) return -6;
            return 1;
        } catch (Exception e) {
            System.out.println("testInterleavedInvokeAndSet: " + e);
            return -99;
        }
    }

    public static TestSlotFieldSetDeep create(String name, int count) {
        TestSlotFieldSetDeep obj = new TestSlotFieldSetDeep();
        obj.name = name;
        obj.count = count;
        return obj;
    }
}
