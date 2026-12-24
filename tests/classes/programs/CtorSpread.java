import java.lang.reflect.Constructor;
import java.io.FileDescriptor;

// Reproduces the DirectByteBufferR constructor pattern:
// 6 params called via Constructor.newInstance(Object[])
// This triggers invokeImpl's default case: target.invokeExact(Object[])
public class CtorSpread {
    int cap; long addr; Object fd; Object unmapper; boolean isSync; Object segment;
    
    protected CtorSpread(int cap, long addr, FileDescriptor fd, Runnable unmapper, boolean isSync, Object segment) {
        this.cap = cap;
        this.addr = addr;
        this.fd = fd;
        this.unmapper = unmapper;
        this.isSync = isSync;
        this.segment = segment;
    }
    
    public static void main(String[] args) throws Exception {
        Constructor<?> c = CtorSpread.class.getDeclaredConstructor(
            int.class, long.class, FileDescriptor.class, Runnable.class, boolean.class, Object.class);
        c.setAccessible(true);
        // This calls invokeImpl with paramCount=6 -> default case -> target.invokeExact(Object[])
        Object obj = c.newInstance(100, 0x1000L, new FileDescriptor(), null, false, null);
        CtorSpread t = (CtorSpread) obj;
        System.out.println(t.cap + " " + t.addr + " " + t.isSync);
    }
}
