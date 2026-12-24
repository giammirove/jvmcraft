import com.sun.jna.Native;

public class JnaVersionTest {
    public static void main(String[] args) {
        try {
            System.out.println("VERSION=" + Native.VERSION);
            System.out.println("VERSION_NATIVE=" + Native.VERSION_NATIVE);
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            Throwable cause = t.getCause();
            while (cause != null) {
                System.out.println("  caused by: " + cause);
                cause = cause.getCause();
            }
        }
    }
}
