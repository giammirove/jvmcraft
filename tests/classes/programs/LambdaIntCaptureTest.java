import java.util.function.IntPredicate;
import java.util.regex.Pattern;

public class LambdaIntCaptureTest {
    // This creates a lambda that captures an int
    static IntPredicate hasFlag(int flags, int flag) {
        return f -> (flags & flag) != 0;
    }

    public static void main(String[] args) {
        IntPredicate p = hasFlag(0x42, 0x02);
        if (!p.test(0)) throw new RuntimeException("Should be true");

        // Also test Pattern.compile which uses similar lambdas
        Pattern pat = Pattern.compile("[a-z]+");
        if (!pat.matcher("hello").matches()) throw new RuntimeException("Pattern failed");

        System.out.println("OK");
    }
}
