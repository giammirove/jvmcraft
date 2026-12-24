import com.sun.jna.Native;

public class JnaSplitTest {
    public static void main(String[] args) {
        try {
            String nv = Native.VERSION_NATIVE;
            System.out.println("VERSION_NATIVE='" + nv + "' len=" + nv.length());
            String[] parts = nv.split("\\.");
            System.out.println("parts=" + java.util.Arrays.toString(parts));
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t);
            t.printStackTrace();
        }
    }
}
