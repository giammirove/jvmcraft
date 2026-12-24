import com.sun.jna.*;
import com.sun.jna.platform.mac.SystemB;

public class MachHostTest {
    public static void main(String[] args) {
        try {
            // Test 1: Direct Function call (bypasses Library proxy)
            Function machHostSelf = Function.getFunction("System", "mach_host_self");
            int port = machHostSelf.invokeInt(new Object[]{});
            System.out.println("mach_host_self()=" + port);

            if (port != 0) {
                // vm_statistics64 is ~112 bytes; HOST_VM_INFO64_COUNT = 38
                Memory vmstat = new Memory(256);
                Memory count = new Memory(4);
                count.setInt(0, 38); // HOST_VM_INFO64_COUNT

                Function hostStats = Function.getFunction("System", "host_statistics64");
                System.out.println("fn_ptr=" + hostStats.toString());
                int ret = hostStats.invokeInt(new Object[]{
                    port, 4, vmstat, count
                });
                System.out.println("host_statistics64 ret=" + ret + " (0x" + Integer.toHexString(ret) + ")");
                if (ret == 0) {
                    System.out.println("free_pages=" + vmstat.getInt(0));
                    System.out.println("active_pages=" + vmstat.getInt(4));
                }
            }

            // Test 2: Through SystemB Library proxy (the crash path)
            System.out.println("Testing SystemB.INSTANCE.mach_host_self...");
            int host2 = SystemB.INSTANCE.mach_host_self();
            System.out.println("SystemB host=" + host2);

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
