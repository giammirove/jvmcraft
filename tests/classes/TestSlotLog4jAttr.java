import org.apache.logging.log4j.core.config.plugins.PluginBuilderAttribute;
import java.lang.reflect.*;

/**
 * Test with ACTUAL Log4j PluginBuilderAttribute annotation.
 */
public class TestSlotLog4jAttr {

    @PluginBuilderAttribute("pattern")
    private String pattern;

    @PluginBuilderAttribute("charset")
    private String charset;

    // Test: read the actual Log4j annotation and inject field
    public static int testLog4jAnnotation() {
        try {
            TestSlotLog4jAttr builder = new TestSlotLog4jAttr();

            for (Field f : TestSlotLog4jAttr.class.getDeclaredFields()) {
                PluginBuilderAttribute attr = f.getAnnotation(PluginBuilderAttribute.class);
                if (attr == null) continue;

                String name = attr.value();
                if (name == null) return -10;
                if (name.isEmpty()) name = f.getName();

                f.setAccessible(true);
                if ("pattern".equals(name)) {
                    f.set(builder, "%d %msg%n");
                } else if ("charset".equals(name)) {
                    f.set(builder, "UTF-8");
                }
            }

            if (builder.pattern == null) return -1;
            if (!"%d %msg%n".equals(builder.pattern)) return -2;
            if (!"UTF-8".equals(builder.charset)) return -3;
            return 1;
        } catch (Throwable t) {
            System.out.println("Error: " + t);
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testLog4jAnnotation: " + testLog4jAnnotation());
    }
}
