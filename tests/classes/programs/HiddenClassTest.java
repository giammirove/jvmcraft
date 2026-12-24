import java.lang.invoke.*;

public class HiddenClassTest {
    public static void main(String[] args) throws Throwable {
        // Create a BoundMethodHandle (Species_L) by binding an argument
        MethodHandle mh = MethodHandles.lookup().findStatic(
            HiddenClassTest.class, "add", MethodType.methodType(int.class, int.class, int.class));
        
        // Bind first argument -> creates BoundMethodHandle$Species_L
        MethodHandle bound = MethodHandles.insertArguments(mh, 0, 10);
        
        System.out.println("bound class: " + bound.getClass().getName());
        System.out.println("bound invoke: " + (int) bound.invoke(32));
        System.out.println("DONE");
    }
    
    public static int add(int a, int b) { return a + b; }
}
