import java.lang.invoke.*;
import java.lang.reflect.*;

public class VmEntryTest {
    int value;
    public VmEntryTest(int v) { this.value = v; }
    
    public static void main(String[] args) throws Throwable {
        // Get the constructor MH
        MethodHandle mh = MethodHandles.lookup().findConstructor(
            VmEntryTest.class, MethodType.methodType(void.class, int.class));
        
        // Check what the form/vmentry looks like
        System.out.println("mh type: " + mh.type());
        System.out.println("mh class: " + mh.getClass().getName());
        
        // Invoke it
        VmEntryTest obj = (VmEntryTest) mh.invoke(42);
        System.out.println("value: " + obj.value);
        System.out.println("DONE");
    }
}
