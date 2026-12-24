import java.util.function.Supplier;

public class MethodRefTest {
    public static void main(String[] args) throws Exception {
        System.out.println("before");
        Supplier<Object> s = Object::new;
        // No string concat (no invokedynamic) - just print a constant
        System.out.println("middle");
    }
}
