import java.lang.reflect.Constructor;

// Test deep inheritance constructor via reflection (like DirectByteBufferR)
// DirectByteBufferR -> DirectByteBuffer -> MappedByteBuffer -> ByteBuffer -> Buffer -> Object
public class CtorDeep {
    // Simulate Buffer hierarchy
    static class A { int mark; int pos; int lim; int cap;
        A(int mark, int pos, int lim, int cap) { this.mark=mark; this.pos=pos; this.lim=lim; this.cap=cap; }
    }
    static class B extends A { long address;
        B(int mark, int pos, int lim, int cap) { super(mark, pos, lim, cap); }
    }
    static class C extends B { Object fd;
        C(int mark, int pos, int lim, int cap) { super(mark, pos, lim, cap); }
    }
    static class D extends C { // like DirectByteBuffer
        D(int cap, long addr, Object fd, Runnable unmapper, boolean isSync, Object segment) {
            super(-1, 0, cap, cap);
            this.address = addr;
            this.fd = fd;
        }
    }
    static class E extends D { // like DirectByteBufferR
        E(int cap, long addr, Object fd, Runnable unmapper, boolean isSync, Object segment) {
            super(cap, addr, fd, unmapper, isSync, segment);
        }
    }

    public static void main(String[] args) throws Exception {
        Constructor<?> c = E.class.getDeclaredConstructor(
            int.class, long.class, Object.class, Runnable.class, boolean.class, Object.class);
        c.setAccessible(true);
        Object obj = c.newInstance(100, 0x1000L, null, null, false, null);
        E e = (E) obj;
        System.out.println(e.cap + " " + e.address);
    }
}
