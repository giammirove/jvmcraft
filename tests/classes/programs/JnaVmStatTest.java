import com.sun.jna.*;
import com.sun.jna.ptr.*;
import com.sun.jna.platform.mac.SystemB;

public class JnaVmStatTest {
    public interface MySystemB extends Library {
        MySystemB INSTANCE = Native.load("System", MySystemB.class);
        int getloadavg(double[] loadavg, int nelem);
        int gettimeofday(Pointer tp, Pointer tzp);
    }

    public static void main(String[] args) {
        try {
            // Test 1: getloadavg with double[]
            System.out.println("test1: getloadavg double[]");
            double[] load = new double[3];
            int ret = MySystemB.INSTANCE.getloadavg(load, 3);
            System.out.println("  ret=" + ret + " load1=" + load[0] + " load5=" + load[1]);

            // Test 2: gettimeofday
            System.out.println("test2: gettimeofday");
            Memory tv = new Memory(16);
            ret = MySystemB.INSTANCE.gettimeofday(tv, null);
            System.out.println("  ret=" + ret + " sec=" + tv.getLong(0));

            // Test 3: Native read/write byte[]
            System.out.println("test3: read/write byte[]");
            Memory mem = new Memory(10);
            byte[] data = {1, 2, 3, 4, 5};
            mem.write(0, data, 0, 5);
            byte[] readBack = new byte[5];
            mem.read(0, readBack, 0, 5);
            System.out.println("  read=[" + readBack[0] + "," + readBack[1] + "," + readBack[2] + "," + readBack[3] + "," + readBack[4] + "]");

            // Test 4: Native read/write int[]
            System.out.println("test4: read/write int[]");
            Memory mem2 = new Memory(20);
            int[] idata = {100, 200, 300, 400, 500};
            mem2.write(0, idata, 0, 5);
            int[] iread = new int[5];
            mem2.read(0, iread, 0, 5);
            System.out.println("  read=[" + iread[0] + "," + iread[1] + "," + iread[2] + "," + iread[3] + "," + iread[4] + "]");

            // Test 5: Native read/write long[]
            System.out.println("test5: read/write long[]");
            Memory mem3 = new Memory(40);
            long[] ldata = {1000000L, 2000000L, 3000000L};
            mem3.write(0, ldata, 0, 3);
            long[] lread = new long[3];
            mem3.read(0, lread, 0, 3);
            System.out.println("  read=[" + lread[0] + "," + lread[1] + "," + lread[2] + "]");

            // Test 6: String to native and back
            System.out.println("test6: String native roundtrip");
            Memory strMem = new Memory(32);
            strMem.setString(0, "Hello JNA!");
            String back = strMem.getString(0);
            System.out.println("  back='" + back + "'");

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
