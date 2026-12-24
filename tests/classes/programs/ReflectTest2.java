import java.lang.reflect.Constructor;

public class ReflectTest2 {
    int x;
    
    public ReflectTest2(int x) {
        this.x = x;
    }
    
    public static void main(String[] args) throws Exception {
        Constructor<?> ctor = ReflectTest2.class.getDeclaredConstructor(int.class);
        Object obj = ctor.newInstance(42);
        ReflectTest2 t = (ReflectTest2) obj;
        System.out.println(t.x);
        System.out.println("DONE");
    }
}
