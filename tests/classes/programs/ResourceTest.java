import java.io.*;
import java.net.URL;
import java.util.*;

public class ResourceTest {
    public static void main(String[] args) throws Exception {
        String name = "META-INF/org/apache/logging/log4j/core/config/plugins/Log4j2Plugins.dat";
        Enumeration<URL> urls = ResourceTest.class.getClassLoader().getResources(name);
        while (urls.hasMoreElements()) {
            URL url = urls.nextElement();
            System.out.println("url: " + url);
            try (InputStream is = url.openStream()) {
                DataInputStream dis = new DataInputStream(new BufferedInputStream(is));
                int cats = dis.readInt();
                System.out.println("  categories: " + cats);
            } catch (Exception e) {
                System.out.println("  ERROR: " + e);
            }
        }
        System.out.println("OK");
    }
}
