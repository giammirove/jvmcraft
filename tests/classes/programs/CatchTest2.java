import java.lang.reflect.InvocationTargetException;

public class CatchTest2 {
    static void inner() throws InvocationTargetException {
        throw new InvocationTargetException(new RuntimeException("inner"));
    }
    static void middle() throws InvocationTargetException {
        inner();
    }
    public static void main(String[] args) {
        try {
            middle();
        } catch (InvocationTargetException e) {
            System.out.println("caught: " + e.getClass().getName());
        }
    }
}
