import oshi.SystemInfo;
import oshi.hardware.HardwareAbstractionLayer;
import oshi.hardware.CentralProcessor;

public class OshiTest {
    public static void main(String[] args) {
        try {
            SystemInfo si = new SystemInfo();
            System.out.println("SystemInfo created");
            HardwareAbstractionLayer hal = si.getHardware();
            System.out.println("HAL created");
            CentralProcessor cpu = hal.getProcessor();
            System.out.println("CPU: " + cpu);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
