import java.time.format.DateTimeFormatter;
import java.time.LocalDateTime;

public class DateFmtTest {
    public static void main(String[] args) {
        DateTimeFormatter fmt = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss");
        String result = fmt.format(LocalDateTime.now());
        System.out.println("formatted: " + result);
        System.out.println("OK");
    }
}
