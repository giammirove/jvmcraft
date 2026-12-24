import java.util.logging.LogManager;

public class LogTest2 {
    public static void main(String[] args) {
        try {
            LogManager lm = LogManager.getLogManager();
            System.out.println("LogManager: " + lm);
        } catch (Throwable t) {
            System.out.println("ERR: " + t.getClass().getName() + ": " + t.getMessage());
        }
    }
}
