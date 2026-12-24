import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.IOKit;
import com.sun.jna.platform.mac.IOKit.*;
import com.sun.jna.platform.mac.IOKitUtil;
import com.sun.jna.platform.mac.CoreFoundation;
import com.sun.jna.platform.mac.CoreFoundation.*;
import com.sun.jna.platform.mac.SystemB;

public class JnaIOKitDeepTest {
    public static void main(String[] args) {
        try {
            IOKit io = IOKit.INSTANCE;
            SystemB sb = SystemB.INSTANCE;

            // Test 1: getloadavg (double[] arg)
            System.out.println("test1: getloadavg");
            double[] loadavg = new double[3];
            int ret = sb.getloadavg(loadavg, 3);
            System.out.println("  ret=" + ret + " load=" + loadavg[0]);

            // Test 2: IOKitUtil.getMatchingServices + iterator + getName + getByteArrayProperty
            System.out.println("test2: IOPlatformDevice iteration with getByteArrayProperty");
            IOIterator iter = IOKitUtil.getMatchingServices("IOPlatformDevice");
            if (iter != null) {
                IORegistryEntry entry;
                int count = 0;
                while ((entry = iter.next()) != null) {
                    String name = entry.getName();
                    if (name != null && name.matches("cpu\\d+")) {
                        byte[] compat = entry.getByteArrayProperty("compatible");
                        if (compat != null) {
                            System.out.println("  " + name + " compatible=" + new String(compat).replace('\0', '|'));
                        } else {
                            System.out.println("  " + name + " compatible=null");
                        }
                        count++;
                    }
                    entry.release();
                    if (count >= 3) break;
                }
                iter.release();
                System.out.println("  found " + count + " cpu entries");
            } else {
                System.out.println("  iter=null");
            }

            // Test 3: IOKitUtil.getMatchingService (singular) for IOPlatformExpertDevice
            System.out.println("test3: IOKitUtil.getMatchingService(IOPlatformExpertDevice)");
            IOService svc = IOKitUtil.getMatchingService("IOPlatformExpertDevice");
            System.out.println("  svc=" + svc);
            if (svc != null) {
                // Use getStringProperty instead — IOPlatformSerialNumber is a CFString not CFData
                String serial = svc.getStringProperty("IOPlatformSerialNumber");
                System.out.println("  serial=" + serial);
                svc.release();
            }

            // Test 4: host_statistics with oshi's CloseableHostCpuLoadInfo
            System.out.println("test4: host_statistics with oshi Structure");
            int host = sb.mach_host_self();
            oshi.jna.Struct.CloseableHostCpuLoadInfo cpuLoadInfo = new oshi.jna.Struct.CloseableHostCpuLoadInfo();
            oshi.jna.ByRef.CloseableIntByReference cpuCount = new oshi.jna.ByRef.CloseableIntByReference(cpuLoadInfo.size() / 4);
            ret = sb.host_statistics(host, 3, cpuLoadInfo, cpuCount);
            System.out.println("  ret=" + ret);
            if (ret == 0) {
                cpuLoadInfo.read();
                System.out.println("  cpu_ticks[0]=" + cpuLoadInfo.cpu_ticks[0]);
            }
            cpuLoadInfo.close();
            cpuCount.close();

            // Test 5: host_processor_info
            System.out.println("test5: host_processor_info");
            IntByReference procCount = new IntByReference();
            PointerByReference procInfo = new PointerByReference();
            IntByReference procInfoCount = new IntByReference();
            ret = sb.host_processor_info(host, 2, procCount, procInfo, procInfoCount);
            System.out.println("  ret=" + ret + " procs=" + procCount.getValue());

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
