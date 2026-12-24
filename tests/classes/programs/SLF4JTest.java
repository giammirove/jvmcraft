import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public class SLF4JTest {
    public static void main(String[] args) {
        Logger logger = LoggerFactory.getLogger("test");
        logger.info("hello from slf4j");
        System.out.println("OK");
    }
}
