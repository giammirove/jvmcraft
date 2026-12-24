import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;
import java.util.function.*;

/**
 * Reproduces the Minecraft czh$b crash pattern:
 * A Record class with fields, accessed through ObjectMethods.bootstrap
 * and RecordComponent accessor MethodHandles.
 *
 * The crash is: ArrayIndexOutOfBoundsException with index -11 (as long)
 * in the RecordCodecBuilder.create path, triggered during <clinit>.
 */
public class TestSlotRecordCodec {

    // Simple record mimicking czh$b (3 fields of object types)
    record SimpleRecord(String name, Integer value, List<String> items) {}

    // Record with primitive + object mix (like Minecraft's codec records)
    record MixedRecord(int id, String label, boolean active) {}

    // Test 1: Record equals via ObjectMethods.bootstrap
    public static int testRecordEquals() {
        SimpleRecord a = new SimpleRecord("hello", 42, List.of("x", "y"));
        SimpleRecord b = new SimpleRecord("hello", 42, List.of("x", "y"));
        SimpleRecord c = new SimpleRecord("world", 99, List.of("z"));

        if (!a.equals(b)) return -1;
        if (a.equals(c)) return -2;
        if (!a.equals(a)) return -3;
        return 1;
    }

    // Test 2: Record hashCode via ObjectMethods.bootstrap
    public static int testRecordHashCode() {
        SimpleRecord a = new SimpleRecord("hello", 42, List.of("x"));
        SimpleRecord b = new SimpleRecord("hello", 42, List.of("x"));

        if (a.hashCode() != b.hashCode()) return -1;
        // Different records should (likely) have different hashCodes
        SimpleRecord c = new SimpleRecord("world", 99, List.of("z"));
        // (not guaranteed, but extremely likely for different values)
        return 1;
    }

    // Test 3: Record toString via ObjectMethods.bootstrap
    public static int testRecordToString() {
        MixedRecord r = new MixedRecord(1, "test", true);
        String s = r.toString();
        if (s == null) return -1;
        if (!s.contains("1")) return -2;
        if (!s.contains("test")) return -3;
        if (!s.contains("true")) return -4;
        return 1;
    }

    // Test 4: Record component accessor via MethodHandle (like codec reads)
    public static int testRecordAccessorMH() {
        try {
            SimpleRecord rec = new SimpleRecord("codec", 77, List.of("a", "b"));

            // Get accessor MH for each component (like RecordCodecBuilder does)
            RecordComponent[] components = SimpleRecord.class.getRecordComponents();
            if (components == null || components.length != 3) return -1;

            MethodHandles.Lookup lookup = MethodHandles.lookup();
            for (RecordComponent comp : components) {
                Method accessor = comp.getAccessor();
                accessor.setAccessible(true);
                Object val = accessor.invoke(rec);
                if (val == null && !"items".equals(comp.getName())) return -2;
            }

            // Direct accessor call
            if (!"codec".equals(rec.name())) return -3;
            if (rec.value() != 77) return -4;
            if (rec.items().size() != 2) return -5;

            return 1;
        } catch (Throwable e) {
            return -100;
        }
    }

    // Test 5: Multiple records in a list (like codec registry)
    public static int testRecordList() {
        List<MixedRecord> records = new ArrayList<>();
        for (int i = 0; i < 50; i++) {
            records.add(new MixedRecord(i, "item" + i, i % 2 == 0));
        }

        // Verify via equals
        MixedRecord expected = new MixedRecord(25, "item25", false);
        if (!records.get(25).equals(expected)) return -1;

        // Verify toString
        String s = records.get(0).toString();
        if (!s.contains("0")) return -2;

        return 1;
    }

    // Test 6: Record with nested record (like codec composition)
    record Inner(int x, int y) {}
    record Outer(String name, Inner pos, List<Inner> history) {}

    public static int testNestedRecord() {
        Inner pos = new Inner(10, 20);
        Outer outer = new Outer("player", pos, List.of(new Inner(1, 2), new Inner(3, 4)));

        if (!"player".equals(outer.name())) return -1;
        if (outer.pos().x() != 10) return -2;
        if (outer.pos().y() != 20) return -3;
        if (outer.history().size() != 2) return -4;
        if (outer.history().get(1).x() != 3) return -5;

        // Test equals on nested
        Outer same = new Outer("player", new Inner(10, 20), List.of(new Inner(1, 2), new Inner(3, 4)));
        if (!outer.equals(same)) return -6;

        return 1;
    }
}
