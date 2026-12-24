import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.Layout;
import java.io.Serializable;

/**
 * Test Class.isAssignableFrom — the exact check Log4j PluginBuilder uses
 * to match created plugin instances to builder fields by type.
 */
public class TestSlotAssignable {

    // Test 1: basic isAssignableFrom
    public static int testBasicAssignable() {
        if (!Object.class.isAssignableFrom(String.class)) return -1;
        if (!CharSequence.class.isAssignableFrom(String.class)) return -2;
        if (String.class.isAssignableFrom(Object.class)) return -3; // false
        if (!String.class.isAssignableFrom(String.class)) return -4; // same class
        return 1;
    }

    // Test 2: interface assignability
    public static int testInterfaceAssignable() {
        if (!Serializable.class.isAssignableFrom(String.class)) return -1;
        if (!Comparable.class.isAssignableFrom(String.class)) return -2;
        if (!Serializable.class.isAssignableFrom(Integer.class)) return -3;
        return 1;
    }

    // Test 3: THE exact check Log4j does — Layout.class.isAssignableFrom(PatternLayout.class)
    public static int testLayoutAssignable() {
        Class<?> layoutClass = Layout.class;
        Class<?> patternLayoutClass = PatternLayout.class;

        if (!layoutClass.isAssignableFrom(patternLayoutClass)) return -1;
        return 1;
    }

    // Test 4: Check with actual instance
    public static int testInstanceOf() {
        PatternLayout layout = PatternLayout.newBuilder()
            .withPattern("%msg%n")
            .build();

        if (layout == null) return -10;
        if (!(layout instanceof Layout)) return -1;
        // PatternLayout does NOT implement Serializable (T extends Serializable is a type bound, not an interface)
        if (Serializable.class.isAssignableFrom(layout.getClass())) return -2;

        // This is what PluginBuilder does: field.getType().isAssignableFrom(value.getClass())
        Class<?> fieldType = Layout.class;
        if (!fieldType.isAssignableFrom(layout.getClass())) return -3;
        return 1;
    }

    // Test 5: isAssignableFrom with generics erased (Layout<? extends Serializable>)
    public static int testGenericFieldType() throws Exception {
        // Simulate: builder has field "Layout<? extends Serializable> layout"
        // The field's raw type is Layout.class
        java.lang.reflect.Field f = TestHolder.class.getDeclaredField("layout");
        Class<?> fieldType = f.getType();

        // fieldType should be Layout (erased)
        if (fieldType != Layout.class) return -1;

        // PatternLayout should be assignable to it
        if (!fieldType.isAssignableFrom(PatternLayout.class)) return -2;
        return 1;
    }

    static class TestHolder {
        Layout<? extends Serializable> layout;
    }

    // Test 6: array of interface checks (like PluginBuilder iterating fields)
    public static int testMultipleFieldMatching() {
        PatternLayout layout = PatternLayout.newBuilder().withPattern("%msg").build();
        if (layout == null) return -10;

        Object[] candidates = { layout, "hello", Integer.valueOf(42) };
        Class<?>[] fieldTypes = { Layout.class, String.class, Number.class };

        for (int i = 0; i < fieldTypes.length; i++) {
            if (!fieldTypes[i].isAssignableFrom(candidates[i].getClass())) {
                return -(100 + i);
            }
        }
        return 1;
    }

    public static void main(String[] args) throws Exception {
        System.out.println("testBasicAssignable: " + testBasicAssignable());
        System.out.println("testInterfaceAssignable: " + testInterfaceAssignable());
        System.out.println("testLayoutAssignable: " + testLayoutAssignable());
        System.out.println("testInstanceOf: " + testInstanceOf());
        System.out.println("testGenericFieldType: " + testGenericFieldType());
        System.out.println("testMultipleFieldMatching: " + testMultipleFieldMatching());
    }
}
