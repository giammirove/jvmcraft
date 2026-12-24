import java.lang.reflect.*;

/**
 * Tests Field.set with complex types, null values, and static fields
 * to reproduce the Log4j PluginBuilder.injectFields failure pattern.
 */
public class FieldSetComplexTest {
    private String pattern;
    private Object config;
    private boolean alwaysWrite;
    private static String defaultPattern = "%m%n";

    public static void main(String[] args) throws Exception {
        FieldSetComplexTest obj = new FieldSetComplexTest();

        // Test 1: Set String field with String value (like Log4j pattern field)
        Field f1 = FieldSetComplexTest.class.getDeclaredField("pattern");
        f1.setAccessible(true);
        f1.set(obj, "%d [%t] %-5level %logger - %msg%n");
        System.out.println("pattern: " + obj.pattern);

        // Test 2: Set Object field with null (like config before init)
        Field f2 = FieldSetComplexTest.class.getDeclaredField("config");
        f2.setAccessible(true);
        f2.set(obj, null);
        System.out.println("config: " + obj.config);

        // Test 3: Set Object field with a value
        f2.set(obj, "configValue");
        System.out.println("config2: " + obj.config);

        // Test 4: Set boolean
        Field f3 = FieldSetComplexTest.class.getDeclaredField("alwaysWrite");
        f3.setAccessible(true);
        f3.set(obj, Boolean.TRUE);
        System.out.println("alwaysWrite: " + obj.alwaysWrite);

        // Test 5: Get static field
        Field f4 = FieldSetComplexTest.class.getDeclaredField("defaultPattern");
        f4.setAccessible(true);
        Object val = f4.get(null);
        System.out.println("static: " + val);

        // Test 6: Set static field
        f4.set(null, "newPattern");
        System.out.println("static2: " + FieldSetComplexTest.defaultPattern);

        System.out.println("OK");
    }
}
