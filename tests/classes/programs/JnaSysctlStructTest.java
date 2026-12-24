import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.SystemB;

public class JnaSysctlStructTest {
    public static void main(String[] args) {
        try {
            SystemB sb = SystemB.INSTANCE;

            // Test sysctl with int[] MIB + Pointer output (how oshi reads sysctl)
            System.out.println("step1: sysctlbyname hw.logicalcpu");
            IntByReference size = new IntByReference(4);
            Memory buf = new Memory(4);
            int ret = sb.sysctlbyname("hw.logicalcpu", buf, size, null, 0);
            System.out.println("  ret=" + ret + " val=" + buf.getInt(0));

            System.out.println("step2: sysctlbyname hw.memsize (long)");
            IntByReference size2 = new IntByReference(8);
            Memory buf2 = new Memory(8);
            ret = sb.sysctlbyname("hw.memsize", buf2, size2, null, 0);
            System.out.println("  ret=" + ret + " val=" + buf2.getLong(0));

            System.out.println("step3: sysctlbyname machdep.cpu.brand_string");
            IntByReference size3 = new IntByReference(0);
            // First call to get size
            ret = sb.sysctlbyname("machdep.cpu.brand_string", null, size3, null, 0);
            System.out.println("  size=" + size3.getValue());
            if (size3.getValue() > 0) {
                Memory buf3 = new Memory(size3.getValue());
                ret = sb.sysctlbyname("machdep.cpu.brand_string", buf3, size3, null, 0);
                System.out.println("  brand=" + buf3.getString(0));
            }

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
