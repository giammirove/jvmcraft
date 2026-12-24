import java.lang.reflect.Constructor;

public class Ctor6Test {
    int a; long b; Object c; Object d; boolean e; Object f;
    public Ctor6Test(int a, long b, Object c, Object d, boolean e, Object f) {
        this.a = a; this.b = b; this.c = c; this.d = d; this.e = e; this.f = f;
    }
    public static void main(String[] args) {
        System.out.println("start");
        try {
            Constructor<?> ctor = Ctor6Test.class.getDeclaredConstructor(
                int.class, long.class, Object.class, Object.class, boolean.class, Object.class);
            System.out.println("got ctor");
            Object obj = ctor.newInstance(42, 100L, "c", "d", true, "f");
            Ctor6Test t = (Ctor6Test) obj;
            System.out.println(t.a + " " + t.b + " " + t.c + " " + t.e);
        } catch (Throwable e) {
            System.out.println("error: " + e.getClass().getName() + ": " + e.getMessage());
            if (e.getCause() != null) System.out.println("cause: " + e.getCause());
        }
        System.out.println("DONE");
    }
}
