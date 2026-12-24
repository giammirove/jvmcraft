import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;

/**
 * Tests field access patterns that exercise get_field/put_field
 * through reflection, VarHandle, and Record component access.
 * Designed to expose descriptor reconstruction bugs in Vec<Slot> storage.
 */
public class TestSlotFieldAccess {

    // Simple class with mixed field types
    static class MixedFields {
        int intField = 42;
        long longField = 123456789L;
        double doubleField = 3.14;
        float floatField = 2.5f;
        boolean boolField = true;
        byte byteField = 7;
        short shortField = 1000;
        char charField = 'A';
        String stringField = "hello";
        Object objField = null;
        int[] intArrayField = new int[]{1, 2, 3};
    }

    // Record with mixed types
    record MixedRecord(int x, long y, String name, double value) {}

    // Record used like Minecraft's codecs
    record CodecRecord(List<String> items, boolean active) {}

    // Test basic field read/write through reflection
    public static int testReflectionFieldAccess() {
        try {
            MixedFields obj = new MixedFields();
            Class<?> clazz = obj.getClass();

            // Read int field
            Field f = clazz.getDeclaredField("intField");
            f.setAccessible(true);
            int intVal = f.getInt(obj);
            if (intVal != 42) return -1;

            // Write int field
            f.setInt(obj, 99);
            if (obj.intField != 99) return -2;

            // Read long field
            Field lf = clazz.getDeclaredField("longField");
            lf.setAccessible(true);
            long longVal = lf.getLong(obj);
            if (longVal != 123456789L) return -3;

            // Write long field
            lf.setLong(obj, 987654321L);
            if (obj.longField != 987654321L) return -4;

            // Read double field
            Field df = clazz.getDeclaredField("doubleField");
            df.setAccessible(true);
            double doubleVal = df.getDouble(obj);
            if (Math.abs(doubleVal - 3.14) > 0.001) return -5;

            // Read boolean field
            Field bf = clazz.getDeclaredField("boolField");
            bf.setAccessible(true);
            boolean boolVal = bf.getBoolean(obj);
            if (!boolVal) return -6;

            // Read String field (object reference)
            Field sf = clazz.getDeclaredField("stringField");
            sf.setAccessible(true);
            String strVal = (String) sf.get(obj);
            if (!"hello".equals(strVal)) return -7;

            // Read array field
            Field af = clazz.getDeclaredField("intArrayField");
            af.setAccessible(true);
            int[] arrVal = (int[]) af.get(obj);
            if (arrVal.length != 3 || arrVal[0] != 1) return -8;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test Record component access
    public static int testRecordComponentAccess() {
        try {
            MixedRecord rec = new MixedRecord(10, 20L, "test", 1.5);

            // Access through component methods
            if (rec.x() != 10) return -1;
            if (rec.y() != 20L) return -2;
            if (!"test".equals(rec.name())) return -3;
            if (Math.abs(rec.value() - 1.5) > 0.001) return -4;

            // Access through reflection
            RecordComponent[] components = MixedRecord.class.getRecordComponents();
            if (components.length != 4) return -5;

            // Get values through accessor methods
            Method xMethod = components[0].getAccessor();
            int xVal = (int) xMethod.invoke(rec);
            if (xVal != 10) return -6;

            Method yMethod = components[1].getAccessor();
            long yVal = (long) yMethod.invoke(rec);
            if (yVal != 20L) return -7;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test VarHandle on array (like codec internals)
    public static int testVarHandleArrayAccess() {
        try {
            VarHandle vh = MethodHandles.arrayElementVarHandle(Object[].class);
            Object[] arr = new Object[10];

            // Set values at various indices
            for (int i = 0; i < 10; i++) {
                vh.set(arr, i, "item" + i);
            }

            // Read back
            for (int i = 0; i < 10; i++) {
                String val = (String) vh.get(arr, i);
                if (!("item" + i).equals(val)) return -(i + 1);
            }

            // CAS operation — use the actual stored ref as expected (not a new String)
            Object expected = arr[5];
            boolean success = vh.compareAndSet(arr, 5, expected, "replaced");
            if (!success) return -11;
            if (!"replaced".equals(arr[5])) return -12;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test VarHandle on fields with mixed types
    public static int testVarHandleFieldAccess() {
        try {
            MixedFields obj = new MixedFields();
            MethodHandles.Lookup lookup = MethodHandles.lookup();

            VarHandle intVH = lookup.findVarHandle(MixedFields.class, "intField", int.class);
            VarHandle longVH = lookup.findVarHandle(MixedFields.class, "longField", long.class);

            // Read
            int intVal = (int) intVH.get(obj);
            if (intVal != 42) return -1;

            long longVal = (long) longVH.get(obj);
            if (longVal != 123456789L) return -2;

            // Write
            intVH.set(obj, 77);
            if (obj.intField != 77) return -3;

            longVH.set(obj, 999L);
            if (obj.longField != 999L) return -4;

            // CAS
            boolean cas = intVH.compareAndSet(obj, 77, 88);
            if (!cas || obj.intField != 88) return -5;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test List.of() which Records use internally
    public static int testListOfWithRecords() {
        try {
            CodecRecord rec = new CodecRecord(List.of("a", "b", "c"), true);
            if (rec.items().size() != 3) return -1;
            if (!"a".equals(rec.items().get(0))) return -2;
            if (!"c".equals(rec.items().get(2))) return -3;
            if (!rec.active()) return -4;

            // Create a list of records
            List<CodecRecord> records = List.of(
                new CodecRecord(List.of("x"), true),
                new CodecRecord(List.of("y", "z"), false)
            );
            if (records.size() != 2) return -5;
            if (!records.get(0).active()) return -6;
            if (records.get(1).active()) return -7;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test field inheritance (parent + child same name)
    static class Parent {
        int value = 10;
        String name = "parent";
    }

    static class Child extends Parent {
        int childValue = 20;
        String childName = "child";
    }

    public static int testFieldInheritance() {
        try {
            Child c = new Child();

            // Read parent fields
            if (c.value != 10) return -1;
            if (!"parent".equals(c.name)) return -2;

            // Read child fields
            if (c.childValue != 20) return -3;
            if (!"child".equals(c.childName)) return -4;

            // Write parent field
            c.value = 99;
            if (c.value != 99) return -5;

            // Through reflection
            Field parentField = Parent.class.getDeclaredField("value");
            parentField.setAccessible(true);
            int pv = parentField.getInt(c);
            if (pv != 99) return -6;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test MethodHandle for field access (like DMH in codecs)
    public static int testMethodHandleFieldAccess() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            MixedFields obj = new MixedFields();

            // Getter MH
            MethodHandle getter = lookup.findGetter(MixedFields.class, "intField", int.class);
            int val = (int) getter.invoke(obj);
            if (val != 42) return -1;

            // Setter MH
            MethodHandle setter = lookup.findSetter(MixedFields.class, "intField", int.class);
            setter.invoke(obj, 55);
            if (obj.intField != 55) return -2;

            // Long getter/setter
            MethodHandle longGetter = lookup.findGetter(MixedFields.class, "longField", long.class);
            long lv = (long) longGetter.invoke(obj);
            if (lv != 123456789L) return -3;

            MethodHandle longSetter = lookup.findSetter(MixedFields.class, "longField", long.class);
            longSetter.invoke(obj, 111L);
            if (obj.longField != 111L) return -4;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Combined test: Record + MethodHandle + Array (mimics RecordCodecBuilder)
    public static int testRecordCodecPattern() {
        try {
            // Simulate what RecordCodecBuilder does:
            // 1. Get record components
            // 2. Create array of component accessors
            // 3. Use MH to read each component
            RecordComponent[] components = MixedRecord.class.getRecordComponents();
            MethodHandle[] accessors = new MethodHandle[components.length];

            MethodHandles.Lookup lookup = MethodHandles.lookup();
            for (int i = 0; i < components.length; i++) {
                accessors[i] = lookup.unreflect(components[i].getAccessor());
            }

            MixedRecord rec = new MixedRecord(42, 100L, "codec", 9.99);

            // Read through accessor MHs (like codec deserialization)
            int x = (int) accessors[0].invoke(rec);
            if (x != 42) return -1;

            long y = (long) accessors[1].invoke(rec);
            if (y != 100L) return -2;

            String name = (String) accessors[2].invoke(rec);
            if (!"codec".equals(name)) return -3;

            double value = (double) accessors[3].invoke(rec);
            if (Math.abs(value - 9.99) > 0.001) return -4;

            // Store results in Object[] (like codec builder does)
            Object[] results = new Object[4];
            for (int i = 0; i < accessors.length; i++) {
                results[i] = accessors[i].invoke(rec);
            }

            // Verify array contents
            if (!Integer.valueOf(42).equals(results[0])) return -5;
            if (!Long.valueOf(100L).equals(results[1])) return -6;
            if (!"codec".equals(results[2])) return -7;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }
}
