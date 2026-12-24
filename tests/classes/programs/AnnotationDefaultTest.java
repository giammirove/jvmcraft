import java.lang.annotation.*;
import java.lang.reflect.*;

/**
 * Tests annotation member defaults - the exact issue causing Log4j date converter errors.
 * When an annotation is used without explicitly specifying members that have defaults,
 * accessing those members must return the default value (not throw IncompleteAnnotationException).
 */
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@interface PluginAttr {
    String value() default "";
    boolean sensitive() default false;
}

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.TYPE)
@interface Plugin {
    String name();
    String category() default "core";
    String elementType() default "filter";
}

@Plugin(name = "test")
public class AnnotationDefaultTest {
    @PluginAttr
    private String myField;

    @PluginAttr(value = "custom", sensitive = true)
    private String myField2;

    public static void main(String[] args) throws Exception {
        // Test 1: Class annotation with defaults
        Plugin plugin = AnnotationDefaultTest.class.getAnnotation(Plugin.class);
        System.out.println("plugin.name: " + plugin.name());
        System.out.println("plugin.category: " + plugin.category());
        System.out.println("plugin.elementType: " + plugin.elementType());

        // Test 2: Field annotation with ALL defaults (no explicit values)
        Field f1 = AnnotationDefaultTest.class.getDeclaredField("myField");
        PluginAttr attr1 = f1.getAnnotation(PluginAttr.class);
        System.out.println("attr1.value: '" + attr1.value() + "'");
        System.out.println("attr1.sensitive: " + attr1.sensitive());

        // Test 3: Field annotation with explicit values
        Field f2 = AnnotationDefaultTest.class.getDeclaredField("myField2");
        PluginAttr attr2 = f2.getAnnotation(PluginAttr.class);
        System.out.println("attr2.value: '" + attr2.value() + "'");
        System.out.println("attr2.sensitive: " + attr2.sensitive());

        System.out.println("OK");
    }
}
