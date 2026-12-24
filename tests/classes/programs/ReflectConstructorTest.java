import java.lang.reflect.Constructor;

public class ReflectConstructorTest {
    int x;
    long y;
    String z;
    
    public ReflectConstructorTest(int x, long y, String z) {
        this.x = x;
        this.y = y;
        this.z = z;
    }
    
    public static void main(String[] args) throws Exception {
        // Test: invoke constructor with long arg via reflection
        Constructor<?> ctor = ReflectConstructorTest.class.getConstructor(int.class, long.class, String.class);
        Object obj = ctor.newInstance(42, 123456789L, "hello");
        ReflectConstructorTest t = (ReflectConstructorTest) obj;
        System.out.println(t.x);
        System.out.println(t.y);
        System.out.println(t.z);
        System.out.println("DONE");
    }
}
