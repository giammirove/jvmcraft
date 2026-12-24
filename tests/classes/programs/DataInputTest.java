import java.io.*;

public class DataInputTest {
    public static void main(String[] args) throws Exception {
        // Write test data using DataOutputStream
        ByteArrayOutputStream baos = new ByteArrayOutputStream();
        DataOutputStream dos = new DataOutputStream(baos);
        dos.writeUTF("hello");
        dos.writeInt(42);
        dos.writeUTF("world");
        dos.close();

        // Read it back using DataInputStream
        byte[] data = baos.toByteArray();
        ByteArrayInputStream bais = new ByteArrayInputStream(data);
        DataInputStream dis = new DataInputStream(bais);
        
        String s1 = dis.readUTF();
        int i1 = dis.readInt();
        String s2 = dis.readUTF();
        dis.close();

        if (!"hello".equals(s1)) {
            throw new RuntimeException("Expected 'hello' got '" + s1 + "'");
        }
        if (i1 != 42) {
            throw new RuntimeException("Expected 42 got " + i1);
        }
        if (!"world".equals(s2)) {
            throw new RuntimeException("Expected 'world' got '" + s2 + "'");
        }
        System.out.println("OK");
    }
}
