import com.sun.jna.*;
public class FrameworkTest {
    public static void main(String[] args) {
        try {
            System.out.println("PTR_SIZE=" + Native.POINTER_SIZE);
            System.out.println("Testing getInstance...");
            NativeLibrary lib = NativeLibrary.getInstance("CoreFoundation");
            System.out.println("lib=" + lib);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
        }
    }
}
