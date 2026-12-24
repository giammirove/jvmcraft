import java.io.*;
import java.util.*;

public class ProcessExecTest {
    public static void main(String[] args) {
        try {
            // Test 1: Simple command
            Process p = Runtime.getRuntime().exec(new String[]{"/usr/bin/uname", "-a"});
            System.out.println("pid=" + p.pid());
            BufferedReader br = new BufferedReader(new InputStreamReader(p.getInputStream()));
            String line;
            while ((line = br.readLine()) != null) {
                System.out.println("stdout: " + line);
            }
            br.close();
            System.out.println("read complete");

            // Test 2: sysctl (what oshi uses)
            Process p2 = Runtime.getRuntime().exec(new String[]{"/usr/sbin/sysctl", "hw.logicalcpu"});
            BufferedReader br2 = new BufferedReader(new InputStreamReader(p2.getInputStream()));
            while ((line = br2.readLine()) != null) {
                System.out.println("sysctl: " + line);
            }
            br2.close();
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
