import com.sun.jna.*;
import com.sun.jna.ptr.*;

public class JnaCallbackTest {
    public interface SystemLib extends Library {
        SystemLib INSTANCE = Native.load("System", SystemLib.class);
        int getpid();
        int mach_host_self();
        int host_statistics64(int host, int flavor, Pointer info, IntByReference count);
    }

    public static void main(String[] args) {
        try {
            // Test 1: Simple no-arg through Library proxy
            System.out.println("Test1: getpid...");
            int pid = SystemLib.INSTANCE.getpid();
            System.out.println("  pid=" + pid);

            // Test 2: mach_host_self through Library proxy
            System.out.println("Test2: mach_host_self...");
            int host = SystemLib.INSTANCE.mach_host_self();
            System.out.println("  host=" + host);

            // Test 3: host_statistics64 through Library proxy with Pointer+IntByReference
            System.out.println("Test3: host_statistics64...");
            Memory vmstat = new Memory(256);
            IntByReference count = new IntByReference(40);
            System.out.println("  vmstat.peer=" + Pointer.nativeValue(vmstat));
            System.out.println("  count.peer=" + Pointer.nativeValue(count.getPointer()));
            int ret = SystemLib.INSTANCE.host_statistics64(host, 4, vmstat, count);
            System.out.println("  ret=" + ret);
            if (ret == 0) {
                System.out.println("  free_pages=" + vmstat.getInt(0));
            }

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
