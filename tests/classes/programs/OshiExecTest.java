import oshi.util.ExecutingCommand;
import java.util.List;

public class OshiExecTest {
    public static void main(String[] args) {
        try {
            List<String> result = ExecutingCommand.runNative("sysctl hw.logicalcpu");
            System.out.println("result=" + result);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
        }
    }
}
