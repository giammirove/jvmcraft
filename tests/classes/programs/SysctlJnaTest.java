import oshi.util.platform.mac.SysctlUtil;

public class SysctlJnaTest {
    public static void main(String[] args) {
        try {
            // This is what MacCentralProcessor calls for logical CPU count
            int cpus = SysctlUtil.sysctl("hw.logicalcpu", 0);
            System.out.println("hw.logicalcpu=" + cpus);
            if (cpus > 0) {
                System.out.println("OK");
            } else {
                System.out.println("FAIL: got " + cpus);
            }
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace(System.out);
        }
    }
}
