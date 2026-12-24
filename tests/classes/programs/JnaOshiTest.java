import com.sun.jna.Native;
import com.sun.jna.platform.mac.SystemB;

public class JnaOshiTest {
    public static void main(String[] args) {
        try {
            // This is exactly what oshi does: access SystemB.INSTANCE
            // which triggers SystemB.<clinit> → Native.load("System", SystemB.class)
            // which triggers Native.<clinit>
            SystemB sb = SystemB.INSTANCE;
            System.out.println("SystemB.INSTANCE=" + sb);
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
