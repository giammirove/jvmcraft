import java.lang.reflect.Constructor;
import java.io.FileDescriptor;
import java.lang.foreign.MemorySegment;

// Exact same signature as DirectByteBufferR(int, long, FD, Runnable, boolean, MemorySegment)
public class CtorExact {
    int cap; long addr; FileDescriptor fd; Runnable unmapper; boolean isSync; MemorySegment seg;
    protected CtorExact(int cap, long addr, FileDescriptor fd, Runnable unmapper, boolean isSync, MemorySegment seg) {
        this.cap = cap; this.addr = addr; this.fd = fd; this.unmapper = unmapper; this.isSync = isSync; this.seg = seg;
    }
    public static void main(String[] args) throws Exception {
        Constructor<?> c = CtorExact.class.getDeclaredConstructor(
            int.class, long.class, FileDescriptor.class, Runnable.class, boolean.class, MemorySegment.class);
        c.setAccessible(true);
        Object obj = c.newInstance(100, 0x1000L, new FileDescriptor(), null, false, null);
        CtorExact t = (CtorExact) obj;
        System.out.println(t.cap + " " + t.addr + " " + t.isSync);
    }
}
