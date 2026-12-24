import org.apache.logging.log4j.core.LoggerContext;
import org.apache.logging.log4j.core.config.Configuration;
import org.apache.logging.log4j.core.Appender;
import java.util.Map;

/**
 * Tests that Log4j XML config loads correctly with all appenders.
 * Fails if PatternLayout/RollingRandomAccessFile creation throws IAE.
 */
public class Log4jXmlTest {
    public static void main(String[] args) throws Exception {
        LoggerContext ctx = (LoggerContext) org.apache.logging.log4j.LogManager.getContext(false);
        Configuration config = ctx.getConfiguration();
        Map<String, Appender> appenders = config.getAppenders();
        System.out.println("Appenders: " + appenders.size());
        for (Map.Entry<String, Appender> e : appenders.entrySet()) {
            System.out.println("  " + e.getKey() + " = " + e.getValue().getClass().getSimpleName());
        }
        // Must have at least Console appender from log4j2.xml
        if (appenders.isEmpty()) {
            throw new AssertionError("No appenders loaded — XML config failed");
        }
        if (!appenders.containsKey("SysOut")) {
            throw new AssertionError("Missing SysOut appender");
        }
        if (!appenders.containsKey("File")) {
            System.out.println("[FATAL] Missing File appender — RollingRandomAccessFile failed");
            System.exit(1);
        }
        System.out.println("OK");
    }
}
