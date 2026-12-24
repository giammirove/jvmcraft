import java.io.*;

public class GsonReadTest {
    public static void main(String[] args) throws Exception {
        InputStream is = GsonReadTest.class.getResourceAsStream("/version.json");
        if (is == null) { System.out.println("SKIP"); return; }
        // Test single byte read (read0)
        int first = is.read();
        if (first != '{') throw new RuntimeException("First byte should be '{', got " + first + " (" + (char)first + ")");
        // Test bulk read
        byte[] buf = new byte[100];
        int n = is.read(buf);
        if (n <= 0) throw new RuntimeException("Bulk read returned " + n);
        is.close();
        System.out.println("OK: first='{', bulk=" + n + " bytes");
    }
}
