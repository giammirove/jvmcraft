import java.io.*;

public class PluginDatTest {
    public static void main(String[] args) throws Exception {
        String path = System.getProperty("user.dir") + "/local/minecraft/server_classes/META-INF/org/apache/logging/log4j/core/config/plugins/Log4j2Plugins.dat";
        // Test with BufferedInputStream (like Log4j does)
        DataInputStream dis = new DataInputStream(new BufferedInputStream(new FileInputStream(path)));
        int count = dis.readInt();
        System.out.println("categories=" + count);
        for (int i = 0; i < count; i++) {
            String category = dis.readUTF();
            int entries = dis.readInt();
            System.out.println("  " + category + " entries=" + entries);
            for (int j = 0; j < entries; j++) {
                dis.readUTF(); dis.readUTF(); dis.readUTF();
                dis.readBoolean(); dis.readBoolean();
            }
        }
        dis.close();
        System.out.println("OK");
    }
}
