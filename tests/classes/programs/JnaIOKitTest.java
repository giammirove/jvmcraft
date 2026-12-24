import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.IOKit;
import com.sun.jna.platform.mac.CoreFoundation;

public class JnaIOKitTest {
    public static void main(String[] args) {
        try {
            IOKit iokit = IOKit.INSTANCE;
            System.out.println("step1: IOMasterPort");
            IntByReference masterPort = new IntByReference();
            int ret = iokit.IOMasterPort(0, masterPort);
            System.out.println("  port=" + masterPort.getValue());

            System.out.println("step2: IOServiceMatching");
            CoreFoundation.CFMutableDictionaryRef dict = iokit.IOServiceMatching("IOPlatformExpertDevice");
            System.out.println("  dict=" + dict);

            System.out.println("step3: IOServiceGetMatchingService");
            IOKit.IOService service = iokit.IOServiceGetMatchingService(masterPort.getValue(), dict);
            System.out.println("  service=" + service);

            System.out.println("step4: IORegistryEntryCreateCFProperties");
            PointerByReference propsRef = new PointerByReference();
            ret = iokit.IORegistryEntryCreateCFProperties(service, propsRef, CoreFoundation.INSTANCE.CFAllocatorGetDefault(), 0);
            System.out.println("  ret=" + ret + " props=" + propsRef.getValue());

            System.out.println("step5: IOObjectRelease");
            iokit.IOObjectRelease(service);
            System.out.println("  released");

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
