import java.lang.management.ManagementFactory;
import java.lang.management.RuntimeMXBean;

public class MXBeanTest {
    public static void main(String[] args) {
        RuntimeMXBean runtime = ManagementFactory.getRuntimeMXBean();
        System.out.println("startTime: " + runtime.getStartTime());
        System.out.println("OK");
    }
}
