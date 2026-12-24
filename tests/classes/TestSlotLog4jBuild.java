import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.config.Configuration;
import org.apache.logging.log4j.core.config.DefaultConfiguration;

/**
 * Test PatternLayout creation directly — the exact failing path in Log4jXmlTest.
 */
public class TestSlotLog4jBuild {

    // Test 1: Create PatternLayout via builder with explicit pattern
    public static int testPatternLayoutBuilder() {
        try {
            PatternLayout layout = PatternLayout.newBuilder()
                .withPattern("%d %msg%n")
                .build();
            if (layout == null) return -1;
            return 1;
        } catch (IllegalArgumentException e) {
            System.out.println("IAE: " + e.getMessage());
            return -2;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            return -99;
        }
    }

    // Test 2: Create PatternLayout with configuration
    public static int testPatternLayoutWithConfig() {
        try {
            Configuration config = new DefaultConfiguration();
            PatternLayout layout = PatternLayout.newBuilder()
                .withPattern("%msg%n")
                .withConfiguration(config)
                .build();
            if (layout == null) return -1;
            return 1;
        } catch (IllegalArgumentException e) {
            System.out.println("IAE: " + e.getMessage());
            return -2;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            return -99;
        }
    }

    // Test 3: Just create the builder — does it instantiate?
    public static int testBuilderCreation() {
        try {
            Object builder = PatternLayout.newBuilder();
            if (builder == null) return -1;
            return 1;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            return -99;
        }
    }

    // Test 4: Exact pattern from minecraft log4j2.xml
    public static int testMinecraftPattern() {
        try {
            PatternLayout layout = PatternLayout.newBuilder()
                .withPattern("[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n")
                .build();
            if (layout == null) return -1;
            return 1;
        } catch (IllegalArgumentException e) {
            System.out.println("IAE: " + e.getMessage());
            return -2;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testBuilderCreation: " + testBuilderCreation());
        System.out.println("testPatternLayoutBuilder: " + testPatternLayoutBuilder());
        System.out.println("testPatternLayoutWithConfig: " + testPatternLayoutWithConfig());
        System.out.println("testMinecraftPattern: " + testMinecraftPattern());
    }
}
