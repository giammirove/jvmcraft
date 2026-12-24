import java.util.Properties;

// Test what LogManager.<init> does before setting configurationLock:
// 1. new Properties()
// 2. new SystemLoggerContext(this)  
// 3. new LoggerContext(this)
// 4. new ReentrantLock() <- if we get here, configurationLock is set
public class LogInitTest {
    public static void main(String[] args) {
        Properties p = new Properties();
        System.out.println("Properties: " + p);
        System.out.println("OK");
    }
}
