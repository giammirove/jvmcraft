import com.sun.jna.Native;
import com.sun.jna.Memory;
import com.sun.jna.Pointer;
import com.sun.jna.platform.mac.SystemB;

public class SysctlTest {
    public static void main(String[] args) {
        try {
            System.out.println("INT_SIZE=" + SystemB.INT_SIZE);
            System.out.println("UINT64_SIZE=" + SystemB.UINT64_SIZE);
            System.out.println("INSTANCE=" + SystemB.INSTANCE);

            // Direct memory test
            Memory m = new Memory(4);
            System.out.println("Memory allocated: " + m.size());
            m.setInt(0, 42);
            System.out.println("setInt OK, getInt=" + m.getInt(0));

            // Sysctl test
            int ncpu = oshi.util.platform.mac.SysctlUtil.sysctl("hw.logicalcpu", 0);
            System.out.println("hw.logicalcpu=" + ncpu);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
