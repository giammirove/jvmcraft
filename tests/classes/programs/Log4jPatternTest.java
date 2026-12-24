import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.config.DefaultConfiguration;

public class Log4jPatternTest {
    public static void main(String[] args) {
        try {
            PatternLayout layout = PatternLayout.newBuilder()
                .withPattern("[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n")
                .withConfiguration(new DefaultConfiguration())
                .build();
            System.out.println("layout=" + layout);
            System.out.println("OK");
        } catch (Exception e) {
            System.out.println("FAIL: " + e);
            e.printStackTrace();
        }
    }
}
