import java.lang.reflect.InvocationTargetException;

public class CatchTest {
    public static void main(String[] args) {
        try {
            throw new InvocationTargetException(new RuntimeException("inner"));
        } catch (InvocationTargetException e) {
            System.out.println("caught: " + e.getClass().getName());
            System.out.println("cause: " + e.getCause().getClass().getName());
        }
    }
}
