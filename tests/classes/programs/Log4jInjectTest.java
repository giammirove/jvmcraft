import java.lang.reflect.*;
import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.config.DefaultConfiguration;

/**
 * Reproduces: MethodHandleObjectFieldAccessorImpl.set throws
 * IllegalArgumentException during Log4j PluginBuilder.injectFields.
 * Forces accessor inflation then sets on a fresh object.
 */
public class Log4jInjectTest {
    public static void main(String[] args) throws Exception {
        // Create builder and get fields
        Object builder1 = PatternLayout.newBuilder();
        Field patternField = builder1.getClass().getDeclaredField("pattern");
        Field cfgField = null;
        Class<?> cls = builder1.getClass();
        while (cls != null) {
            try { cfgField = cls.getDeclaredField("configuration"); break; }
            catch (NoSuchFieldException e) { cls = cls.getSuperclass(); }
        }
        patternField.setAccessible(true);
        if (cfgField != null) cfgField.setAccessible(true);

        // Inflate accessor by calling set many times on same field
        for (int i = 0; i < 20; i++) {
            patternField.set(builder1, "pattern_" + i);
        }
        System.out.println("after inflation: " + patternField.get(builder1));

        // Now create a NEW builder and try to set via the inflated accessor
        Object builder2 = PatternLayout.newBuilder();
        try {
            patternField.set(builder2, "[%d{HH:mm:ss}] test");
            System.out.println("builder2.pattern=" + patternField.get(builder2));
        } catch (IllegalArgumentException e) {
            System.out.println("FAIL on builder2: " + e);
        }

        // Also test setting Configuration field on the new builder
        if (cfgField != null) {
            try {
                cfgField.set(builder2, new DefaultConfiguration());
                System.out.println("builder2.config=" + cfgField.get(builder2));
            } catch (IllegalArgumentException e) {
                System.out.println("FAIL config on builder2: " + e);
            }
        }

        System.out.println("OK");
    }
}
