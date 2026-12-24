import java.lang.reflect.Constructor;

public class CtorReflect {
    int value;
    public CtorReflect(int v) { this.value = v; }
    
    public static void main(String[] args) {
        System.out.println("start");
        try {
            Constructor<CtorReflect> c = CtorReflect.class.getDeclaredConstructor(int.class);
            System.out.println("got ctor");
            CtorReflect obj = c.newInstance(42);
            System.out.println("created: " + obj.value);
        } catch (Throwable t) {
            System.out.println("error: " + t.getClass().getName() + ": " + t.getMessage());
            if (t.getCause() != null) {
                System.out.println("cause: " + t.getCause().getClass().getName() + ": " + t.getCause().getMessage());
            }
        }
        System.out.println("DONE");
    }
}
