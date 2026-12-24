import java.lang.annotation.*;
import java.lang.reflect.*;

@Retention(RetentionPolicy.RUNTIME)
@interface MyPlugin { String value(); }

@MyPlugin("test")
public class AnnotationTest {
    public static void main(String[] args) {
        // Just get the annotation directly
        Annotation[] anns = AnnotationTest.class.getAnnotations();
        System.out.println("count: " + anns.length);
        for (Annotation a : anns) {
            System.out.println("ann: " + a.annotationType().getName());
        }
        System.out.println("OK");
    }
}
