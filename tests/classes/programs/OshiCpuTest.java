import oshi.SystemInfo;
import oshi.hardware.CentralProcessor;

public class OshiCpuTest {
    public static void main(String[] args) {
        try {
            SystemInfo si = new SystemInfo();
            CentralProcessor cpu = si.getHardware().getProcessor();
            System.out.println("logical=" + cpu.getLogicalProcessorCount());
            System.out.println("physical=" + cpu.getPhysicalProcessorCount());
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            Throwable c = t.getCause();
            while (c != null) {
                System.out.println("  caused by: " + c);
                c = c.getCause();
            }
        }
    }
}
