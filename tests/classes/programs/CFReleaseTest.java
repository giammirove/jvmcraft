import com.sun.jna.platform.mac.CoreFoundation;

public class CFReleaseTest {
    public static void main(String[] args) {
        try {
            CoreFoundation cf = CoreFoundation.INSTANCE;
            System.out.println("INSTANCE=" + cf);
            // Call CFRelease with null (should be handled gracefully)
            cf.CFRelease(null);
            System.out.println("OK - CFRelease called");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
        }
    }
}
