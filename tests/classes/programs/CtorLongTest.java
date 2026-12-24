import java.lang.reflect.Constructor;

public class CtorLongTest {
    int a;
    long b;
    String c;
    
    public CtorLongTest(int a, long b, String c) {
        this.a = a;
        this.b = b;
        this.c = c;
    }
    
    public static void main(String[] args) {
        System.out.println("start");
        try {
            Constructor<?> ctor = CtorLongTest.class.getDeclaredConstructor(int.class, long.class, String.class);
            System.out.println("got ctor");
            Object obj = ctor.newInstance(42, 123456789L, "hello");
            CtorLongTest t = (CtorLongTest) obj;
            System.out.println(t.a);
            System.out.println(t.b);
            System.out.println(t.c);
        } catch (Throwable e) {
            System.out.println("error: " + e.getClass().getName() + ": " + e.getMessage());
            if (e.getCause() != null) System.out.println("cause: " + e.getCause().getClass().getName() + ": " + e.getCause().getMessage());
        }
        System.out.println("DONE");
    }
}
