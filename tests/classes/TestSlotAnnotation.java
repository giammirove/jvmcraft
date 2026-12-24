import java.lang.annotation.*;
import java.lang.reflect.*;

/**
 * Test annotation attribute reading — the exact pattern Log4j uses
 * for @PluginBuilderAttribute with defaults.
 */
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@interface Config {
    String value() default "";
    boolean required() default false;
    int order() default 0;
}

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.TYPE)
@interface Plugin {
    String name();
    String category() default "core";
}

@Plugin(name = "TestLayout")
public class TestSlotAnnotation {
    @Config(value = "pattern", required = true, order = 1)
    private String pattern;

    @Config
    private String charset;

    @Config(value = "alwaysWriteExceptions", required = false)
    private boolean alwaysWrite;

    // Test 1: read annotation with explicit values
    public static int testExplicitValues() {
        try {
            Field f = TestSlotAnnotation.class.getDeclaredField("pattern");
            Config c = f.getAnnotation(Config.class);
            if (c == null) return -1;
            if (!"pattern".equals(c.value())) return -2;
            if (!c.required()) return -3;
            if (c.order() != 1) return -4;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 2: read annotation with ALL defaults
    public static int testDefaultValues() {
        try {
            Field f = TestSlotAnnotation.class.getDeclaredField("charset");
            Config c = f.getAnnotation(Config.class);
            if (c == null) return -1;
            if (!"".equals(c.value())) return -2;  // default ""
            if (c.required()) return -3;            // default false
            if (c.order() != 0) return -4;          // default 0
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 3: class annotation
    public static int testClassAnnotation() {
        try {
            Plugin p = TestSlotAnnotation.class.getAnnotation(Plugin.class);
            if (p == null) return -1;
            if (!"TestLayout".equals(p.name())) return -2;
            if (!"core".equals(p.category())) return -3;  // default
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 4: Field.set via reflection (the builder pattern)
    public static int testFieldSet() {
        try {
            TestSlotAnnotation obj = new TestSlotAnnotation();
            Field f = TestSlotAnnotation.class.getDeclaredField("pattern");
            f.setAccessible(true);
            f.set(obj, "hello%n");
            String val = (String) f.get(obj);
            if (!"hello%n".equals(val)) return -2;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 5: Field.set boolean
    public static int testFieldSetBoolean() {
        try {
            TestSlotAnnotation obj = new TestSlotAnnotation();
            Field f = TestSlotAnnotation.class.getDeclaredField("alwaysWrite");
            f.setAccessible(true);
            f.setBoolean(obj, true);
            boolean val = f.getBoolean(obj);
            if (!val) return -2;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 6: iterate annotations and read all values
    public static int testIterateAnnotations() {
        try {
            int count = 0;
            for (Field f : TestSlotAnnotation.class.getDeclaredFields()) {
                Config c = f.getAnnotation(Config.class);
                if (c != null) {
                    count++;
                    // Just access all methods to ensure proxy works
                    String v = c.value();
                    boolean r = c.required();
                    int o = c.order();
                }
            }
            if (count < 3) return -(100 + count);
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testExplicitValues: " + testExplicitValues());
        System.out.println("testDefaultValues: " + testDefaultValues());
        System.out.println("testClassAnnotation: " + testClassAnnotation());
        System.out.println("testFieldSet: " + testFieldSet());
        System.out.println("testFieldSetBoolean: " + testFieldSetBoolean());
        System.out.println("testIterateAnnotations: " + testIterateAnnotations());
    }
}
