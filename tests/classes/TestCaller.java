import java.lang.reflect.Modifier;

/** Calls a method without parameters, on a new object unless it is static, and prints its result: TestCaller CLASS METHOD. */
public class TestCaller {
    public static void main(String[] args) throws Exception {
        var method = Class.forName(args[0]).getDeclaredMethod(args[1]);
        method.setAccessible(true);
        Object receiver = null;
        if (!Modifier.isStatic(method.getModifiers())) {
            receiver = method.getDeclaringClass().getConstructor().newInstance();
        }
        System.out.println(method.invoke(receiver));
    }
}
