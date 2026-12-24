import java.lang.reflect.*;

/**
 * Test Field.set via MH-based FieldAccessor — the exact path that fails
 * when the same Field accessor is reused for different object instances.
 */
public class TestSlotFieldSet {
    String name;
    int count;
    boolean flag;

    // Test 1: single Field.set on a String field
    public static int testSingleFieldSet() {
        try {
            TestSlotFieldSet obj = new TestSlotFieldSet();
            Field f = TestSlotFieldSet.class.getDeclaredField("name");
            f.setAccessible(true);
            f.set(obj, "hello");
            if (!"hello".equals(obj.name)) return -1;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    // Test 2: Field.set twice on SAME field, different objects
    public static int testDoubleFieldSet() {
        try {
            Field f = TestSlotFieldSet.class.getDeclaredField("name");
            f.setAccessible(true);

            TestSlotFieldSet obj1 = new TestSlotFieldSet();
            f.set(obj1, "first");
            if (!"first".equals(obj1.name)) return -1;

            TestSlotFieldSet obj2 = new TestSlotFieldSet();
            f.set(obj2, "second");
            if (!"second".equals(obj2.name)) return -2;
            if (!"first".equals(obj1.name)) return -3;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    // Test 3: Field.set on multiple fields of same object
    public static int testMultiFieldSet() {
        try {
            TestSlotFieldSet obj = new TestSlotFieldSet();
            Field[] fields = TestSlotFieldSet.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj, "val");
                else if (f.getType() == int.class) f.set(obj, Integer.valueOf(42));
                else if (f.getType() == boolean.class) f.set(obj, Boolean.TRUE);
            }
            if (!"val".equals(obj.name)) return -1;
            if (obj.count != 42) return -2;
            if (!obj.flag) return -3;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    // Test 4: Field.set on multiple fields, TWO objects (reuses cached accessors)
    public static int testMultiFieldSetTwice() {
        try {
            Field[] fields = TestSlotFieldSet.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);

            TestSlotFieldSet obj1 = new TestSlotFieldSet();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj1, "A");
                else if (f.getType() == int.class) f.set(obj1, Integer.valueOf(1));
                else if (f.getType() == boolean.class) f.set(obj1, Boolean.TRUE);
            }

            TestSlotFieldSet obj2 = new TestSlotFieldSet();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj2, "B");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(2));
                else if (f.getType() == boolean.class) f.set(obj2, Boolean.FALSE);
            }

            if (!"A".equals(obj1.name)) return -1;
            if (obj1.count != 1) return -2;
            if (!obj1.flag) return -3;
            if (!"B".equals(obj2.name)) return -4;
            if (obj2.count != 2) return -5;
            if (obj2.flag) return -6;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    // Test 5: Method.invoke THEN Field.set (the exact pattern that triggers the bug)
    public static int testMethodInvokeThenFieldSet() {
        try {
            // Step 1: Method.invoke (creates MH-based MethodAccessor)
            Method m = TestSlotFieldSet.class.getDeclaredMethod("factory", String.class);
            m.setAccessible(true);
            Object result = m.invoke(null, "created");
            if (result == null) return -10;
            if (!"created".equals(((TestSlotFieldSet)result).name)) return -11;

            // Step 2: Field.set (creates MH-based FieldAccessor — may conflict)
            TestSlotFieldSet obj = new TestSlotFieldSet();
            Field f = TestSlotFieldSet.class.getDeclaredField("name");
            f.setAccessible(true);
            f.set(obj, "injected");
            if (!"injected".equals(obj.name)) return -1;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    // Test 6: Method.invoke THEN Field.set on MULTIPLE fields (closest to PluginBuilder pattern)
    public static int testMethodInvokeThenMultiFieldSet() {
        try {
            // Step 1: Method.invoke
            Method m = TestSlotFieldSet.class.getDeclaredMethod("factory", String.class);
            m.setAccessible(true);
            m.invoke(null, "step1");

            // Step 2: Field.set on all fields of a NEW object
            TestSlotFieldSet obj1 = new TestSlotFieldSet();
            Field[] fields = TestSlotFieldSet.class.getDeclaredFields();
            AccessibleObject.setAccessible(fields, true);
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj1, "X");
                else if (f.getType() == int.class) f.set(obj1, Integer.valueOf(99));
                else if (f.getType() == boolean.class) f.set(obj1, Boolean.TRUE);
            }

            // Step 3: Method.invoke AGAIN
            m.invoke(null, "step3");

            // Step 4: Field.set on ANOTHER new object (accessor reused from step 2)
            TestSlotFieldSet obj2 = new TestSlotFieldSet();
            for (Field f : fields) {
                if (f.getType() == String.class) f.set(obj2, "Y");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(77));
                else if (f.getType() == boolean.class) f.set(obj2, Boolean.FALSE);
            }

            if (!"X".equals(obj1.name)) return -1;
            if (obj1.count != 99) return -2;
            if (!"Y".equals(obj2.name)) return -3;
            if (obj2.count != 77) return -4;
            return 1;
        } catch (Exception e) {
            return -99;
        }
    }

    public static TestSlotFieldSet factory(String name) {
        TestSlotFieldSet obj = new TestSlotFieldSet();
        obj.name = name;
        return obj;
    }
}
