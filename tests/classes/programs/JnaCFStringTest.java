import com.sun.jna.*;
import com.sun.jna.platform.mac.CoreFoundation;
import com.sun.jna.platform.mac.CoreFoundation.*;

public class JnaCFStringTest {
    public static void main(String[] args) {
        try {
            System.out.println("step1: CFStringCreateWithCharacters");
            String test = "hello world";
            char[] chars = test.toCharArray();
            Memory charBuf = new Memory(chars.length * 2);
            for (int i = 0; i < chars.length; i++) {
                charBuf.setShort(i * 2, (short) chars[i]);
            }
            Function cfStringCreate = Function.getFunction("CoreFoundation", "CFStringCreateWithCharacters");
            long cfStr = cfStringCreate.invokeLong(new Object[]{null, charBuf, Integer.valueOf(chars.length)});
            System.out.println("  cfStr=" + cfStr);

            System.out.println("step2: CFStringGetLength");
            Function cfStrLen = Function.getFunction("CoreFoundation", "CFStringGetLength");
            int len = cfStrLen.invokeInt(new Object[]{new Pointer(cfStr)});
            System.out.println("  len=" + len);

            System.out.println("step3: CFRelease");
            Function cfRelease = Function.getFunction("CoreFoundation", "CFRelease");
            cfRelease.invokeVoid(new Object[]{new Pointer(cfStr)});
            System.out.println("  released");

            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
