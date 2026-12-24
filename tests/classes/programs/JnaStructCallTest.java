import com.sun.jna.*;
import com.sun.jna.ptr.*;

public class JnaStructCallTest {
    public static class HostCpuLoadInfo extends Structure {
        public int[] cpu_ticks = new int[4];
        
        @Override
        protected java.util.List<String> getFieldOrder() {
            return java.util.Arrays.asList("cpu_ticks");
        }
    }

    public interface SystemLib extends Library {
        SystemLib INSTANCE = Native.load("System", SystemLib.class);
        int mach_host_self();
        // HOST_CPU_LOAD_INFO = 3
        int host_statistics(int host, int flavor, Structure info, IntByReference count);
    }

    public static void main(String[] args) {
        try {
            System.out.println("Test: host_statistics with Structure...");
            int host = SystemLib.INSTANCE.mach_host_self();
            System.out.println("  host=" + host);

            HostCpuLoadInfo info = new HostCpuLoadInfo();
            IntByReference count = new IntByReference(info.size() / 4);
            System.out.println("  info.size=" + info.size());
            System.out.println("  info.peer=" + Pointer.nativeValue(info.getPointer()));
            System.out.println("  count=" + count.getValue());

            int ret = SystemLib.INSTANCE.host_statistics(host, 3, info, count);
            System.out.println("  ret=" + ret);
            if (ret == 0) {
                info.read();
                System.out.println("  cpu_ticks[0]=" + info.cpu_ticks[0]);
                System.out.println("  cpu_ticks[1]=" + info.cpu_ticks[1]);
            }

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
