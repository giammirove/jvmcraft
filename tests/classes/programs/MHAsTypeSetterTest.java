import java.lang.reflect.*;
import java.lang.invoke.*;

/**
 * Reproduces the Log4j PatternLayout setter failure by using Field.set
 * via reflection (which internally uses MethodHandleObjectFieldAccessorImpl)
 * on multiple DIFFERENT objects with the SAME Field reflective accessor,
 * then repeating many times to trigger accessor inflation and compilation.
 */
public class MHAsTypeSetterTest {
    static class Builder {
        String pattern = "%m%n";
    }

    public static void main(String[] args) throws Exception {
        Field f = Builder.class.getDeclaredField("pattern");
        f.setAccessible(true);

        // Create many objects and set via the same Field — triggers MH accessor compilation
        for (int i = 0; i < 50; i++) {
            Builder b = new Builder();
            f.set(b, "value_" + i);
            if (!b.pattern.equals("value_" + i)) {
                System.out.println("[FATAL] Failed at iteration " + i + ": expected value_" + i + " got " + b.pattern);
                System.exit(1);
            }
        }
        System.out.println("All 50 iterations OK");

        // Now test with the compiled accessor on a fresh object
        Builder fresh = new Builder();
        f.set(fresh, "final_value");
        System.out.println("fresh.pattern=" + fresh.pattern);

        System.out.println("OK");
    }
}
