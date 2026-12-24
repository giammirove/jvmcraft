import java.lang.annotation.*;
import java.lang.reflect.*;
import java.util.*;

/**
 * Reproduce Log4j PluginBuilder pattern exactly:
 * 1. XML config has attributes like pattern="%d %msg%n"
 * 2. PluginBuilder finds fields with @PluginBuilderAttribute
 * 3. Matches config attribute names to annotation values
 * 4. Converts strings via TypeConverter (for String, it's identity)
 * 5. Sets field via reflection
 * 6. Calls build() which validates required fields
 *
 * The key difference from our passing tests: this uses a Map lookup
 * (simulating the config node) and annotation proxy method calls
 * in a loop with string comparison.
 */

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@interface PluginBuilderAttribute {
    String value() default "";
}

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@interface Required {}

public class TestSlotPluginBuilder {
    @PluginBuilderAttribute("pattern")
    @Required
    private String pattern;

    @PluginBuilderAttribute("charset")
    private String charset;

    @PluginBuilderAttribute("alwaysWriteExceptions")
    private boolean alwaysWriteExceptions;

    @PluginBuilderAttribute("noConsoleNoAnsi")
    private boolean noConsoleNoAnsi;

    public String getPattern() { return pattern; }

    // Simulates Log4j PluginBuilder.injectFields
    public static TestSlotPluginBuilder buildFromConfig(Map<String, String> config) throws Exception {
        TestSlotPluginBuilder builder = new TestSlotPluginBuilder();

        for (Field field : TestSlotPluginBuilder.class.getDeclaredFields()) {
            PluginBuilderAttribute attr = field.getAnnotation(PluginBuilderAttribute.class);
            if (attr == null) continue;

            String attrName = attr.value();
            if (attrName == null || attrName.isEmpty()) {
                attrName = field.getName();
            }

            String configValue = config.get(attrName);
            if (configValue == null) continue;

            field.setAccessible(true);
            Class<?> type = field.getType();

            if (type == String.class) {
                field.set(builder, configValue);
            } else if (type == boolean.class) {
                field.setBoolean(builder, Boolean.parseBoolean(configValue));
            } else if (type == int.class) {
                field.setInt(builder, Integer.parseInt(configValue));
            }
        }

        return builder;
    }

    // Test 1: Basic builder from config map
    public static int testBasicBuilder() {
        try {
            Map<String, String> config = new HashMap<>();
            config.put("pattern", "%d{HH:mm:ss} [%t] %-5level %msg%n");
            config.put("charset", "UTF-8");
            config.put("alwaysWriteExceptions", "true");

            TestSlotPluginBuilder b = buildFromConfig(config);
            if (b.pattern == null) return -1;
            if (!b.pattern.contains("%d")) return -2;
            if (!"UTF-8".equals(b.charset)) return -3;
            if (!b.alwaysWriteExceptions) return -4;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 2: Validate required fields
    public static int testRequiredValidation() {
        try {
            Map<String, String> config = new HashMap<>();
            config.put("pattern", "%msg%n");

            TestSlotPluginBuilder b = buildFromConfig(config);

            // Check all @Required fields are non-null
            for (Field f : TestSlotPluginBuilder.class.getDeclaredFields()) {
                if (f.isAnnotationPresent(Required.class)) {
                    f.setAccessible(true);
                    Object val = f.get(b);
                    if (val == null) return -1;
                }
            }
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 3: Missing required field should remain null
    public static int testMissingRequired() {
        try {
            Map<String, String> config = new HashMap<>();
            // Don't set "pattern" — it should remain null
            config.put("charset", "UTF-8");

            TestSlotPluginBuilder b = buildFromConfig(config);
            if (b.pattern != null) return -1;  // should be null
            if (!"UTF-8".equals(b.charset)) return -2;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 4: annotation value() used as config key lookup
    public static int testAnnotationValueAsKey() {
        try {
            Map<String, String> config = new HashMap<>();
            config.put("noConsoleNoAnsi", "true");

            TestSlotPluginBuilder b = buildFromConfig(config);
            if (!b.noConsoleNoAnsi) return -1;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 5: Multiple builders (like Log4j creating multiple appenders)
    public static int testMultipleBuilders() {
        try {
            Map<String, String> config1 = new HashMap<>();
            config1.put("pattern", "%d %msg%n");

            Map<String, String> config2 = new HashMap<>();
            config2.put("pattern", "[%t] %msg");
            config2.put("charset", "ASCII");

            TestSlotPluginBuilder b1 = buildFromConfig(config1);
            TestSlotPluginBuilder b2 = buildFromConfig(config2);

            if (!"%d %msg%n".equals(b1.pattern)) return -1;
            if (!"[%t] %msg".equals(b2.pattern)) return -2;
            if (b1.charset != null) return -3;  // not set in config1
            if (!"ASCII".equals(b2.charset)) return -4;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testBasicBuilder: " + testBasicBuilder());
        System.out.println("testRequiredValidation: " + testRequiredValidation());
        System.out.println("testMissingRequired: " + testMissingRequired());
        System.out.println("testAnnotationValueAsKey: " + testAnnotationValueAsKey());
        System.out.println("testMultipleBuilders: " + testMultipleBuilders());
    }
}
