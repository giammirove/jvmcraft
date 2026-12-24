import org.apache.logging.log4j.core.LoggerContext;
import org.apache.logging.log4j.core.config.Configuration;
import org.apache.logging.log4j.core.config.ConfigurationSource;
import org.apache.logging.log4j.core.config.xml.XmlConfiguration;
import org.apache.logging.log4j.core.Appender;
import java.io.*;
import java.util.Map;

/**
 * Test Log4j XML config parsing pipeline — the exact path that fails.
 */
public class TestSlotLog4jXml {

    static final String SIMPLE_XML =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n" +
        "<Configuration status=\"OFF\">\n" +
        "  <Appenders>\n" +
        "    <Console name=\"TestConsole\" target=\"SYSTEM_OUT\">\n" +
        "      <PatternLayout pattern=\"%d %msg%n\"/>\n" +
        "    </Console>\n" +
        "  </Appenders>\n" +
        "  <Loggers>\n" +
        "    <Root level=\"info\">\n" +
        "      <AppenderRef ref=\"TestConsole\"/>\n" +
        "    </Root>\n" +
        "  </Loggers>\n" +
        "</Configuration>\n";

    // Test 1: Parse XML config and get appenders
    public static int testXmlConfigParse() {
        try {
            InputStream is = new ByteArrayInputStream(SIMPLE_XML.getBytes("UTF-8"));
            ConfigurationSource source = new ConfigurationSource(is);
            LoggerContext ctx = new LoggerContext("test");
            XmlConfiguration config = new XmlConfiguration(ctx, source);
            config.initialize();
            config.start();

            Map<String, Appender> appenders = config.getAppenders();
            if (appenders == null) return -1;
            if (appenders.isEmpty()) return -2;
            if (!appenders.containsKey("TestConsole")) return -3;

            Appender console = appenders.get("TestConsole");
            if (console == null) return -4;
            if (console.getLayout() == null) return -5;

            config.stop();
            return 1;
        } catch (Throwable t) {
            System.out.println("Error: " + t.getClass().getName() + ": " + t.getMessage());
            if (t.getCause() != null) {
                System.out.println("Cause: " + t.getCause().getClass().getName() + ": " + t.getCause().getMessage());
            }
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testXmlConfigParse: " + testXmlConfigParse());
    }
}
