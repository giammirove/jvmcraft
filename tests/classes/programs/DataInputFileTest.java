import java.io.*;

public class DataInputFileTest {
    public static void main(String[] args) throws Exception {
        // Write test data to a file
        String path = "/tmp/test_data.bin";
        DataOutputStream dos = new DataOutputStream(new FileOutputStream(path));
        dos.writeUTF("hello");
        dos.writeUTF("world");
        dos.close();

        // Read it back from file
        DataInputStream dis = new DataInputStream(new FileInputStream(path));
        String s1 = dis.readUTF();
        String s2 = dis.readUTF();
        dis.close();

        if (!"hello".equals(s1)) {
            throw new RuntimeException("Expected 'hello' got '" + s1 + "'");
        }
        if (!"world".equals(s2)) {
            throw new RuntimeException("Expected 'world' got '" + s2 + "'");
        }
        System.out.println("OK");
    }
}
