import java.lang.reflect.Method;

public class ReflectInvokeTest {
    public static int add(int a, int b) { return a + b; }
    
    public static void main(String[] args) throws Exception {
        // Test: Method.invoke with primitive args (via invoke0)
        Method m = ReflectInvokeTest.class.getMethod("add", int.class, int.class);
        Object result = m.invoke(null, 3, 4);
        System.out.println("add: " + result);
        
        // Test: Method.invoke returning char
        Method m2 = String.class.getMethod("charAt", int.class);
        Object result2 = m2.invoke("hello", 0);
        System.out.println("charAt: " + result2);
        
        // Test: Method.invoke returning int (0 args)
        Method m3 = String.class.getMethod("length");
        Object result3 = m3.invoke("hello");
        System.out.println("length: " + result3);
        
        System.out.println("OK");
    }
}
