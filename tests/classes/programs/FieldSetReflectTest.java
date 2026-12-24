import java.lang.reflect.*;

/**
 * Reproduces the Log4j PluginBuilder pattern: create an object, then
 * use Field.set to inject values via reflection (the exact path that
 * PluginBuilder.injectFields uses).
 */
public class FieldSetReflectTest {
    private String pattern;
    private Object configuration;
    private boolean alwaysWriteExceptions;

    public static void main(String[] args) throws Exception {
        // Create builder instance
        FieldSetReflectTest builder = new FieldSetReflectTest();

        // Get all declared fields
        Field[] fields = FieldSetReflectTest.class.getDeclaredFields();
        System.out.println("fields: " + fields.length);

        // Set each field via reflection (like PluginBuilder.injectFields)
        for (Field f : fields) {
            f.setAccessible(true);
            String name = f.getName();
            Class<?> type = f.getType();
            System.out.println("  field: " + name + " type: " + type.getName());

            // Inject a value based on type
            if (type == String.class) {
                f.set(builder, "test_" + name);
            } else if (type == boolean.class) {
                f.set(builder, true);
            } else if (type == Object.class) {
                f.set(builder, "object_value");
            }
        }

        // Verify
        System.out.println("pattern: " + builder.pattern);
        System.out.println("config: " + builder.configuration);
        System.out.println("alwaysWrite: " + builder.alwaysWriteExceptions);
        System.out.println("OK");
    }
}
