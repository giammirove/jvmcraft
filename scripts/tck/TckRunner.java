import junit.framework.Test;
import junit.framework.TestResult;
import java.lang.reflect.Method;

/**
 * Drives one JSR-166 TCK test class (openjdk-src/test/jdk/java/util/concurrent/tck/)
 * in-process. The TCK's own main() calls System.exit(1) on failure, which would
 * kill the host (cargo test) process — this runner invokes the class's suite()
 * reflectively and THROWS on failure instead, so the embedding harness sees a
 * normal Java exception.
 *
 * Usage: TckRunner <TestClassName>
 */
public class TckRunner {
    public static void main(String[] args) throws Exception {
        Class<?> cls = Class.forName(args[0]);
        Method m = cls.getDeclaredMethod("suite");
        Test suite = (Test) m.invoke(null);
        TestResult result = new junit.textui.TestRunner().doRun(suite);
        if (!result.wasSuccessful()) {
            throw new RuntimeException(
                "TCK " + args[0] + " FAILED: "
                + result.failureCount() + " failures, "
                + result.errorCount() + " errors ("
                + result.runCount() + " run)");
        }
        System.out.println("TCK " + args[0] + " OK (" + result.runCount() + " tests)");
    }
}
