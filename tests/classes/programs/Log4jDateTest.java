import org.apache.logging.log4j.core.pattern.DatePatternConverter;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.impl.Log4jLogEvent;

public class Log4jDateTest {
    public static void main(String[] args) {
        // Directly create the DatePatternConverter like Log4j's PatternParser does
        String[] options = {"HH:mm:ss"};
        DatePatternConverter converter = DatePatternConverter.newInstance(options);
        System.out.println("converter: " + converter);
        StringBuilder sb = new StringBuilder();
        LogEvent event = Log4jLogEvent.newBuilder().setTimeMillis(System.currentTimeMillis()).build();
        converter.format(event, sb);
        System.out.println("formatted: " + sb.toString());
        System.out.println("OK");
    }
}
