import java.io.*;

public class BulkReadTest {
    public static void main(String[] args) throws Exception {
        InputStream is = BulkReadTest.class.getResourceAsStream("/version.json");
        if (is == null) { System.out.println("SKIP"); return; }
        InputStreamReader reader = new InputStreamReader(is);
        // Call ayp.a(Reader) like t.a() does
        Object result = ayp.a(reader);
        reader.close();
        System.out.println("OK: " + (result != null ? result.getClass().getSimpleName() : "null"));
    }
}
