import java.lang.invoke.*;

public class HiddenClassDefine {
    public static void main(String[] args) throws Throwable {
        // Test 1: Simple MethodHandle binding (triggers Species_L creation)
        MethodHandle mh = MethodHandles.lookup().findStatic(
            HiddenClassDefine.class, "add", MethodType.methodType(int.class, int.class, int.class));
        MethodHandle bound = MethodHandles.insertArguments(mh, 0, 10);
        int result = (int) bound.invoke(32);
        System.out.println(result);
        
        // Test 2: String concat (triggers Species_LL and compileToBytecode)
        String s = "result=" + result;
        System.out.println(s);
        System.out.println("DONE");
    }
    
    public static int add(int a, int b) { return a + b; }
}
