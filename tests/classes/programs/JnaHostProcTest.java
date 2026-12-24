import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.SystemB;

public class JnaHostProcTest {
    public static void main(String[] args) {
        try {
            SystemB sb = SystemB.INSTANCE;
            
            System.out.println("step1: mach_host_self");
            int host = sb.mach_host_self();
            System.out.println("  host=" + host);

            System.out.println("step2: host_processor_info (PROCESSOR_CPU_LOAD_INFO=2)");
            IntByReference procCount = new IntByReference();
            PointerByReference procInfo = new PointerByReference();
            IntByReference procInfoCount = new IntByReference();
            int ret = sb.host_processor_info(host, 2, procCount, procInfo, procInfoCount);
            System.out.println("  ret=" + ret);
            System.out.println("  procCount=" + procCount.getValue());
            System.out.println("  procInfoCount=" + procInfoCount.getValue());

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
