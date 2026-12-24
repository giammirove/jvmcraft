import java.lang.reflect.Constructor;
import java.lang.foreign.MemorySegment;

// Test: constructor with MemorySegment param via reflection
public class CtorMemSeg {
    int cap; long addr; boolean sync; MemorySegment seg;
    CtorMemSeg(int cap, long addr, boolean sync, MemorySegment seg) {
        this.cap = cap; this.addr = addr; this.sync = sync; this.seg = seg;
    }
    public static void main(String[] args) throws Exception {
        Constructor<?> c = CtorMemSeg.class.getDeclaredConstructor(
            int.class, long.class, boolean.class, MemorySegment.class);
        c.setAccessible(true);
        Object obj = c.newInstance(100, 0x1000L, false, null);
        CtorMemSeg t = (CtorMemSeg) obj;
        System.out.println(t.cap + " " + t.addr + " " + t.sync);
    }
}
