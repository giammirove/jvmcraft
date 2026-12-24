import java.lang.reflect.*;

/**
 * Test the JDK's internal FieldAccessor path — exercises unreflectField + asType
 * exactly as jdk.internal.reflect.MethodHandleAccessorFactory does.
 * The key difference from TestSlotFieldSet: this uses inheritance hierarchies
 * and the specific pattern where the accessor is cached in the root Field.
 */
public class TestSlotFieldAccessor {

    // Superclass with fields
    static class Base {
        String baseField;
        int baseInt;
    }

    // Subclass adds more fields
    static class Sub extends Base {
        String subField;
        boolean subFlag;
        Object subRef;
    }

    // Test 1: Field.set on inherited field via subclass getDeclaredFields
    public static int testInheritedFieldSet() {
        try {
            Sub obj = new Sub();
            // Access baseField through the Base class's Field
            Field f = Base.class.getDeclaredField("baseField");
            f.setAccessible(true);
            f.set(obj, "inherited");
            if (!"inherited".equals(obj.baseField)) return -1;

            // Second call (reuses accessor)
            Sub obj2 = new Sub();
            f.set(obj2, "second");
            if (!"second".equals(obj2.baseField)) return -2;
            return 1;
        } catch (Exception e) {
            System.out.println("testInheritedFieldSet: " + e);
            return -99;
        }
    }

    // Test 2: Walk all fields from subclass up to superclass (like TypeUtil.getAllDeclaredFields)
    public static int testWalkHierarchyFields() {
        try {
            // Collect all fields (like Log4j's TypeUtil.getAllDeclaredFields)
            java.util.List<Field> allFields = new java.util.ArrayList<>();
            Class<?> c = Sub.class;
            while (c != Object.class) {
                for (Field f : c.getDeclaredFields()) {
                    allFields.add(f);
                }
                c = c.getSuperclass();
            }
            AccessibleObject.setAccessible(allFields.toArray(new AccessibleObject[0]), true);

            // Set all on first object
            Sub obj1 = new Sub();
            for (Field f : allFields) {
                if (f.getType() == String.class) f.set(obj1, "v1");
                else if (f.getType() == int.class) f.set(obj1, Integer.valueOf(10));
                else if (f.getType() == boolean.class) f.set(obj1, Boolean.TRUE);
                else if (f.getType() == Object.class) f.set(obj1, "ref1");
            }

            // Set all on second object (same Field instances → reuses accessors)
            Sub obj2 = new Sub();
            for (Field f : allFields) {
                if (f.getType() == String.class) f.set(obj2, "v2");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(20));
                else if (f.getType() == boolean.class) f.set(obj2, Boolean.FALSE);
                else if (f.getType() == Object.class) f.set(obj2, "ref2");
            }

            if (!"v1".equals(obj1.subField)) return -1;
            if (!"v1".equals(obj1.baseField)) return -2;
            if (obj1.baseInt != 10) return -3;
            if (!obj1.subFlag) return -4;
            if (!"v2".equals(obj2.subField)) return -5;
            if (!"v2".equals(obj2.baseField)) return -6;
            if (obj2.baseInt != 20) return -7;
            if (obj2.subFlag) return -8;
            return 1;
        } catch (Exception e) {
            System.out.println("testWalkHierarchyFields: " + e);
            return -99;
        }
    }

    // Test 3: Method.invoke on factory then field walk (exact PluginBuilder pattern)
    public static int testFactoryThenHierarchyWalk() {
        try {
            // Step 1: invoke factory method via reflection
            Method factory = TestSlotFieldAccessor.class.getDeclaredMethod("createSub", String.class, int.class);
            factory.setAccessible(true);
            Object result = factory.invoke(null, "factoryCreated", 55);
            if (result == null) return -10;

            // Step 2: walk hierarchy fields on a NEW object (like PluginBuilder.injectFields)
            java.util.List<Field> allFields = new java.util.ArrayList<>();
            Class<?> c = Sub.class;
            while (c != Object.class) {
                for (Field f : c.getDeclaredFields()) allFields.add(f);
                c = c.getSuperclass();
            }
            AccessibleObject.setAccessible(allFields.toArray(new AccessibleObject[0]), true);

            Sub obj = new Sub();
            for (Field f : allFields) {
                if (f.getType() == String.class) f.set(obj, "injected");
                else if (f.getType() == int.class) f.set(obj, Integer.valueOf(77));
                else if (f.getType() == boolean.class) f.set(obj, Boolean.TRUE);
                else if (f.getType() == Object.class) f.set(obj, "data");
            }

            if (!"injected".equals(obj.subField)) return -1;
            if (!"injected".equals(obj.baseField)) return -2;
            if (obj.baseInt != 77) return -3;
            if (!obj.subFlag) return -4;

            // Step 3: invoke factory again then walk again (tests stability)
            factory.invoke(null, "factory2", 88);

            Sub obj2 = new Sub();
            for (Field f : allFields) {
                if (f.getType() == String.class) f.set(obj2, "second");
                else if (f.getType() == int.class) f.set(obj2, Integer.valueOf(99));
                else if (f.getType() == boolean.class) f.set(obj2, Boolean.FALSE);
                else if (f.getType() == Object.class) f.set(obj2, "data2");
            }

            if (!"second".equals(obj2.subField)) return -5;
            if (obj2.baseInt != 99) return -6;
            return 1;
        } catch (Exception e) {
            System.out.println("testFactoryThenHierarchyWalk: " + e);
            return -99;
        }
    }

    // Test 4: Field.get and Field.set interleaved (getter + setter MH chains)
    public static int testGetSetInterleaved() {
        try {
            Sub obj = new Sub();
            obj.baseField = "original";
            obj.baseInt = 100;

            Field fStr = Base.class.getDeclaredField("baseField");
            Field fInt = Base.class.getDeclaredField("baseInt");
            fStr.setAccessible(true);
            fInt.setAccessible(true);

            // Get then set
            String val = (String) fStr.get(obj);
            if (!"original".equals(val)) return -1;
            fStr.set(obj, "modified");
            val = (String) fStr.get(obj);
            if (!"modified".equals(val)) return -2;

            int ival = (Integer) fInt.get(obj);
            if (ival != 100) return -3;
            fInt.set(obj, 200);
            ival = (Integer) fInt.get(obj);
            if (ival != 200) return -4;

            // Same on different object
            Sub obj2 = new Sub();
            fStr.set(obj2, "obj2");
            fInt.set(obj2, 300);
            if (!"obj2".equals(fStr.get(obj2))) return -5;
            if ((Integer) fInt.get(obj2) != 300) return -6;
            return 1;
        } catch (Exception e) {
            System.out.println("testGetSetInterleaved: " + e);
            return -99;
        }
    }

    public static Sub createSub(String name, int val) {
        Sub s = new Sub();
        s.baseField = name;
        s.baseInt = val;
        s.subField = name + "_sub";
        return s;
    }
}
