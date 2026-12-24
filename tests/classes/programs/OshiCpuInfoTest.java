import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.IOKit;
import com.sun.jna.platform.mac.IOKit.*;
import com.sun.jna.platform.mac.CoreFoundation;
import com.sun.jna.platform.mac.CoreFoundation.*;
import com.sun.jna.platform.mac.SystemB;

public class OshiCpuInfoTest {
    public static void main(String[] args) {
        try {
            IOKit io = IOKit.INSTANCE;
            SystemB sb = SystemB.INSTANCE;

            // Full IOPlatformDevice iteration (what queryCompatibleStrings does)
            System.out.println("step1: Full IOPlatformDevice iteration");
            IntByReference port = new IntByReference();
            io.IOMasterPort(0, port);
            CFMutableDictionaryRef dict = io.IOServiceMatching("IOPlatformDevice");
            PointerByReference iterRef = new PointerByReference();
            int ret = io.IOServiceGetMatchingServices(port.getValue(), dict, iterRef);
            System.out.println("  ret=" + ret);

            if (ret == 0 && iterRef.getValue() != null) {
                IOIterator iter = new IOIterator(iterRef.getValue());
                IORegistryEntry entry;
                int total = 0;
                while ((entry = io.IOIteratorNext(iter)) != null) {
                    total++;
                    Memory nameBuf = new Memory(128);
                    io.IORegistryEntryGetName(entry, nameBuf);
                    String name = nameBuf.getString(0);
                    if (name.matches("cpu\\d+")) {
                        System.out.println("  " + name);
                    }
                    io.IOObjectRelease(entry);
                    if (total > 200) {
                        System.out.println("  INFINITE LOOP! total=" + total);
                        System.exit(1);
                    }
                }
                System.out.println("  total entries: " + total);
            }

            // host_processor_info (what updateProcessorTicks does)
            System.out.println("step2: host_processor_info");
            int host = sb.mach_host_self();
            IntByReference procCount = new IntByReference();
            PointerByReference procInfo = new PointerByReference();
            IntByReference procInfoCount = new IntByReference();
            ret = sb.host_processor_info(host, 2, procCount, procInfo, procInfoCount);
            System.out.println("  ret=" + ret + " procs=" + procCount.getValue());

            // Runtime.exec (what getFeatureFlags via ExecutingCommand does)
            System.out.println("step3: Runtime.exec sysctl");
            Process p = Runtime.getRuntime().exec(new String[]{"/usr/sbin/sysctl", "hw.optional"});
            java.io.BufferedReader br = new java.io.BufferedReader(new java.io.InputStreamReader(p.getInputStream()));
            String line;
            int lines = 0;
            while ((line = br.readLine()) != null) {
                lines++;
                if (lines <= 2) System.out.println("  " + line);
            }
            p.waitFor();
            System.out.println("  total lines: " + lines);

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
