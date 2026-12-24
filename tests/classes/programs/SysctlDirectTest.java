import com.sun.jna.*;

public class SysctlDirectTest {
    public static void main(String[] args) {
        try {
            // Use Function.getFunction to call sysctlbyname
            Function sysctl = Function.getFunction("System", "sysctlbyname");
            System.out.println("Function=" + sysctl);

            // Allocate buffers
            Memory resultBuf = new Memory(8);
            resultBuf.setInt(0, 0);

            Memory sizeBuf = new Memory(8);
            sizeBuf.setLong(0, 4); // sizeof(int)
            System.out.println("sizeBuf value=" + sizeBuf.getLong(0));

            // Call: sysctlbyname("hw.logicalcpu", oldp, oldlenp, NULL, 0)
            int ret = sysctl.invokeInt(new Object[] {
                "hw.logicalcpu", resultBuf, sizeBuf, null, new NativeLong(0)
            });
            System.out.println("ret=" + ret + " errno=" + Native.getLastError());
            if (ret == 0) {
                System.out.println("hw.logicalcpu=" + resultBuf.getInt(0));
            }
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
