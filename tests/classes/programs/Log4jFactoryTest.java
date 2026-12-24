import java.lang.reflect.*;
import java.lang.annotation.*;

public class Log4jFactoryTest {
    public static void main(String[] args) throws Exception {
        Class<?> builderClass = Class.forName("org.apache.logging.log4j.core.layout.PatternLayout$Builder");
        Field f = builderClass.getDeclaredField("pattern");
        Annotation[] anns = f.getDeclaredAnnotations();
        System.out.println("count: " + anns.length);
        if (anns.length > 0) {
            System.out.println("type: " + anns[0].annotationType().getName());
        }
        System.out.println("OK");
    }
}
