import java.lang.reflect.Constructor;
import java.io.FileDescriptor;

public class CtorDBBR {
    int cap; long addr; Object fd; Object unmapper; boolean isSync; Object segment;
    protected CtorDBBR(int cap, long addr, FileDescriptor fd, Runnable unmapper, boolean isSync, Object segment) {
        this.cap = cap; this.addr = addr; this.fd = fd; this.unmapper = unmapper; this.isSync = isSync; this.segment = segment;
    }
    public static void main(String[] args) {
        System.out.println("start");
        try {
            Constructor<?> c = CtorDBBR.class.getDeclaredConstructor(
                int.class, long.class, FileDescriptor.class, Runnable.class, boolean.class, Object.class);
            c.setAccessible(true);
            Object obj = c.newInstance(100, 0x1000L, new FileDescriptor(), null, false, null);
            CtorDBBR t = (CtorDBBR) obj;
            System.out.println(t.cap + " " + t.addr + " " + t.isSync);
        } catch (Throwable e) {
            System.out.println("error: " + e.getClass().getName() + ": " + e.getMessage());
            if (e.getCause() != null) System.out.println("cause: " + e.getCause().getClass().getName());
        }
        System.out.println("DONE");
    }
}
