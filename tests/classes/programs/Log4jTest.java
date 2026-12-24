import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.Logger;

public class Log4jTest {
    public static void main(String[] args) {
        Logger logger = LogManager.getLogger("test");
        logger.info("Hello!");
        System.out.println("OK");
    }
}
