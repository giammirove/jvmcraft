import java.time.format.DateTimeFormatter;
import java.time.LocalDateTime;

public class SimpleDateFmtTest {
    public static void main(String[] args) {
        // Test date/time formatting
        DateTimeFormatter fmt = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss");
        String result = fmt.format(LocalDateTime.now());
        System.out.println("formatted: " + result);
        if (result.length() < 19) {
            throw new RuntimeException("Bad format: " + result);
        }
        System.out.println("OK");
    }
}

