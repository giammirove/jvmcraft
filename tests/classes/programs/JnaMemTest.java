import com.sun.jna.Memory;
import com.sun.jna.Pointer;
import com.sun.jna.Native;

public class JnaMemTest {
    public static void main(String[] args) {
        try {
            long ptr = Native.malloc(64);
            System.out.println("malloc(64)=" + ptr);

            Pointer p = new Pointer(ptr);
            System.out.println("Pointer.peer=" + Pointer.nativeValue(p));

            Memory m = new Memory(32);
            System.out.println("Memory.peer=" + Pointer.nativeValue(m));
            System.out.println("Memory.size=" + m.size());

            // Write a string to memory and read it back
            byte[] hello = "hello".getBytes();
            m.write(0, hello, 0, hello.length);
            m.setByte(hello.length, (byte)0); // null terminator
            System.out.println("getString=" + m.getString(0));

            Native.free(ptr);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
