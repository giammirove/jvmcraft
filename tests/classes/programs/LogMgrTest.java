import java.util.logging.LogManager;
import java.util.logging.Logger;

public class LogMgrTest {
    public static void main(String[] args) {
        LogManager mgr = LogManager.getLogManager();
        System.out.println("mgr: " + mgr);
        Logger logger = Logger.getLogger("test");
        System.out.println("logger: " + logger);
        System.out.println("OK");
    }
}
