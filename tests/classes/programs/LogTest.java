import java.util.logging.Logger;

public class LogTest {
    public static void main(String[] args) {
        Logger logger = Logger.getLogger("test");
        logger.info("hello from logger");
        System.out.println("OK");
    }
}
