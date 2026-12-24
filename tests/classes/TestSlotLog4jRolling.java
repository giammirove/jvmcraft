import org.apache.logging.log4j.core.appender.RollingRandomAccessFileAppender;
import org.apache.logging.log4j.core.appender.rolling.*;
import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.config.DefaultConfiguration;
import org.apache.logging.log4j.core.config.Configuration;
import java.io.File;

/**
 * Reproduce RollingRandomAccessFileAppender creation failure.
 */
public class TestSlotLog4jRolling {

    // Test 1: Just create the builder
    public static int testBuilderCreate() {
        try {
            var builder = RollingRandomAccessFileAppender.newBuilder();
            if (builder == null) return -1;
            return 1;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            return -99;
        }
    }

    // Test 2: Build with all required params
    public static int testFullBuild() {
        try {
            // Ensure logs dir exists
            new File("logs").mkdirs();

            Configuration config = new DefaultConfiguration();
            PatternLayout layout = PatternLayout.newBuilder()
                .withPattern("[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n")
                .withConfiguration(config)
                .build();

            TriggeringPolicy policy = TimeBasedTriggeringPolicy.newBuilder()
                .build();

            RollingRandomAccessFileAppender appender = RollingRandomAccessFileAppender.newBuilder()
                .setName("File")
                .withFileName("logs/latest.log")
                .withFilePattern("logs/%d{yyyy-MM-dd}-%i.log.gz")
                .withLayout(layout)
                .withPolicy(policy)
                .setConfiguration(config)
                .build();

            if (appender == null) return -1;
            return 1;
        } catch (IllegalArgumentException e) {
            System.out.println("IAE: " + e.getMessage());
            return -2;
        } catch (IllegalStateException e) {
            System.out.println("ISE: " + e.getMessage());
            return -3;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            if (t.getCause() != null) {
                System.out.println("  Cause: " + t.getCause().getClass().getName() + ": " + t.getCause().getMessage());
            }
            return -99;
        }
    }

    // Test 3: Minimal — just fileName + filePattern + policy (no layout)
    public static int testMinimalBuild() {
        try {
            new File("logs").mkdirs();
            Configuration config = new DefaultConfiguration();

            TriggeringPolicy policy = TimeBasedTriggeringPolicy.newBuilder().build();

            RollingRandomAccessFileAppender appender = RollingRandomAccessFileAppender.newBuilder()
                .setName("TestFile")
                .withFileName("logs/test.log")
                .withFilePattern("logs/test-%i.log")
                .withPolicy(policy)
                .setConfiguration(config)
                .build();

            if (appender == null) return -1;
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
        System.out.println("testBuilderCreate: " + testBuilderCreate());
        System.out.println("testMinimalBuild: " + testMinimalBuild());
        System.out.println("testFullBuild: " + testFullBuild());
    }
}
