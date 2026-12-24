import oshi.SystemInfo;
import oshi.hardware.HardwareAbstractionLayer;
import oshi.hardware.CentralProcessor;
import oshi.util.platform.mac.SysctlUtil;

public class OshiProcessorTest {
  public static void main(String[] args) {
    try {
      // Step 1: Direct sysctl (works)
      int cpus = SysctlUtil.sysctl("hw.logicalcpu", 0);
      System.out.println("direct sysctl hw.logicalcpu=" + cpus);

      // Step 2: sysctl long
      long memsize = SysctlUtil.sysctl("hw.memsize", 0L);
      System.out.println("hw.memsize=" + memsize);

      // Step 3: sysctl String
      String brand = SysctlUtil.sysctl("machdep.cpu.brand_string", "");
      System.out.println("brand=" + brand);

      // Step 4: SystemInfo -> Processor
      System.out.println("Creating SystemInfo...");
      SystemInfo si = new SystemInfo();
      System.out.println("Getting HAL...");
      HardwareAbstractionLayer hal = si.getHardware();
      System.out.println("Getting Processor...");
      CentralProcessor proc = hal.getProcessor();
      System.out.println("logicalCPU=" + proc.getLogicalProcessorCount());
      System.out.println("OK");
    } catch (Throwable t) {
      System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
      t.printStackTrace(System.out);
    }
  }
}
