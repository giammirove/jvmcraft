import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.concurrent.atomic.AtomicIntegerFieldUpdater;
import java.util.concurrent.atomic.AtomicReferenceFieldUpdater;
import sun.misc.Unsafe;

/** Where instance fields lie in an object, and that each one keeps to its own bytes. */
public class TestFieldLayout {
    static class Empty {}
    static class OneByte { byte b; }
    static class OneLong { long l; }
    static class Mixed { byte b; long l; short s; Object o; int i; char c; boolean z; double d; float f; String t; }
    static class Hole { long l; byte b; }
    static class InHole extends Hole { short s; byte b2; Object o; int i; }
    static class Deeper extends InHole { byte b; long l; boolean z; Object o; }
    static class RefFirst { Object a; long l; Object b; }
    static class RefSub extends RefFirst { int i; Object a; byte x; }
    static class Bytes { byte a, b, c, d, e; }
    static class BytesSub extends Bytes { byte f; char g; int h; long i; }
    static class NoFieldsSub extends Empty { double d; Object o; }

    static long digest;
    static void mix(long v) { digest = digest * 31 + v; }

    static Unsafe unsafe() throws Exception {
        Field f = Unsafe.class.getDeclaredField("theUnsafe");
        f.setAccessible(true);
        return (Unsafe) f.get(null);
    }

    @SuppressWarnings("deprecation")
    static void offsets(Unsafe u, Class<?>... classes) {
        for (Class<?> c : classes) {
            StringBuilder sb = new StringBuilder(c.getName()).append(':');
            for (Class<?> k = c; k != null; k = k.getSuperclass()) {
                for (Field f : k.getDeclaredFields()) {
                    if (Modifier.isStatic(f.getModifiers())) continue;
                    long off = u.objectFieldOffset(f);
                    sb.append(' ').append(f.getName()).append('=').append(off);
                    mix(off);
                }
            }
            System.out.println(sb);
        }
    }

    static class Cells {
        volatile byte b1, b2; volatile short s1, s2; volatile char c1; volatile boolean z1, z2;
        volatile int i1, i2; volatile long l1; volatile float f1; volatile double d1; volatile Object o1, o2;
        long sum() {
            return b1 + 3L * b2 + 5L * s1 + 7L * s2 + 11L * c1 + (z1 ? 13 : 0) + (z2 ? 17 : 0) + 19L * i1 + 23L * i2
                + 29 * l1 + 31L * Float.floatToIntBits(f1) + 37 * Double.doubleToLongBits(d1)
                + (o1 == null ? 0 : 41L * o1.hashCode()) + (o2 == null ? 0 : 43L * o2.hashCode());
        }
    }

    /** Extreme values next to each other: a store too wide shows in a neighbour. */
    static void neighbours() {
        Cells c = new Cells();
        c.b1 = -1; mix(c.sum()); c.b2 = Byte.MIN_VALUE; mix(c.sum());
        c.s1 = -1; mix(c.sum()); c.s2 = Short.MIN_VALUE; mix(c.sum());
        c.c1 = '\uffff'; mix(c.sum()); c.z1 = true; mix(c.sum()); c.z2 = true; c.z1 = false; mix(c.sum());
        c.i1 = -1; mix(c.sum()); c.i2 = Integer.MIN_VALUE; mix(c.sum());
        c.l1 = -1; mix(c.sum()); c.f1 = Float.NEGATIVE_INFINITY; mix(c.sum()); c.d1 = -0.0; mix(c.sum());
        c.o1 = "one"; mix(c.sum()); c.o2 = "two"; mix(c.sum());
        c.b1++; c.s1--; c.c1++; c.i1 += 7; c.l1 *= 3; c.o1 = null; mix(c.sum());
        System.out.println("neighbours " + digest);
    }

    static void handles() throws Exception {
        MethodHandles.Lookup l = MethodHandles.lookup();
        Cells c = new Cells();
        VarHandle b = l.findVarHandle(Cells.class, "b2", byte.class), s = l.findVarHandle(Cells.class, "s1", short.class),
            ch = l.findVarHandle(Cells.class, "c1", char.class), z = l.findVarHandle(Cells.class, "z2", boolean.class),
            i = l.findVarHandle(Cells.class, "i2", int.class), j = l.findVarHandle(Cells.class, "l1", long.class),
            f = l.findVarHandle(Cells.class, "f1", float.class), d = l.findVarHandle(Cells.class, "d1", double.class),
            o = l.findVarHandle(Cells.class, "o2", Object.class);
        c.b1 = 5; c.s2 = 6; c.i1 = 8; c.o1 = "keep";
        boolean ok = b.compareAndSet(c, (byte) 0, (byte) -9) & !b.compareAndSet(c, (byte) 0, (byte) 1)
            & s.compareAndSet(c, (short) 0, (short) -300) & ch.compareAndSet(c, '\0', '\u8000')
            & z.compareAndSet(c, false, true) & i.compareAndSet(c, 0, -5) & j.compareAndSet(c, 0L, Long.MIN_VALUE)
            & f.compareAndSet(c, 0f, -1.5f) & d.compareAndSet(c, 0d, 2.5d) & o.compareAndSet(c, null, "ref")
            & !o.compareAndSet(c, null, "no");
        mix(c.sum());
        mix((byte) b.getAndAdd(c, (byte) 100)); mix((short) s.getAndAdd(c, (short) 7)); mix((int) i.getAndAdd(c, 9));
        mix((long) j.getAndAdd(c, -1L)); mix((byte) b.getVolatile(c)); mix((char) ch.getAndSet(c, 'x'));
        mix(((String) o.getAndSet(c, "last")).hashCode()); mix(c.sum());
        AtomicIntegerFieldUpdater<Cells> iu = AtomicIntegerFieldUpdater.newUpdater(Cells.class, "i1");
        AtomicReferenceFieldUpdater<Cells, Object> ou =
            AtomicReferenceFieldUpdater.newUpdater(Cells.class, Object.class, "o1");
        mix(iu.addAndGet(c, -100)); ok &= ou.compareAndSet(c, "keep", "other"); mix(c.sum());
        System.out.println("handles " + ok + " " + digest);
    }

    static class Copy extends Deeper implements Cloneable {
        Copy() { super.o = "o"; ((InHole) this).i = -1; ((Hole) this).l = 77; ((Hole) this).b = -3; z = true; l = -8; }
        Copy copy() throws Exception { return (Copy) clone(); }
        long sum() {
            return ((InHole) this).i + 3 * ((Hole) this).l + 5 * ((Hole) this).b + 7 * l + (z ? 11 : 0)
                + 13L * super.o.hashCode() + ((InHole) this).s;
        }
    }
    static class Node { int id; Node next; Object tag; Node(int id, Node next) { this.id = id; this.next = next; tag = id; } }

    /** Objects whose first field is -1, moved by collections, their references followed. */
    static void collections() throws Exception {
        Node head = null;
        Copy[] copies = new Copy[500];
        for (int r = 0; r < 20; r++) {
            head = null;
            for (int i = 0; i < 20000; i++) head = new Node(-1 - (i & 1), head);
            for (int i = 0; i < copies.length; i++) copies[i] = (copies[i] == null ? new Copy() : copies[i]).copy();
        }
        System.gc();
        long sum = 0;
        for (Node n = head; n != null; n = n.next) sum += n.id * 3L + (Integer) n.tag;
        for (Copy c : copies) sum += c.sum();
        mix(sum);
        System.out.println("collections " + sum);
    }

    public static int run() throws Exception {
        digest = 0;
        offsets(unsafe(), Empty.class, OneByte.class, OneLong.class, Mixed.class, Hole.class, InHole.class, Deeper.class,
            RefFirst.class, RefSub.class, Bytes.class, BytesSub.class, NoFieldsSub.class, Cells.class, Integer.class,
            Long.class, String.class, java.util.HashMap.class, java.util.ArrayList.class, java.util.Vector.class,
            java.util.concurrent.locks.ReentrantLock.class, java.math.BigDecimal.class, java.net.URL.class,
            java.nio.ByteBuffer.class, java.util.TreeMap.class, java.io.BufferedInputStream.class);
        neighbours();
        handles();
        collections();
        return (int) (digest ^ digest >>> 32);
    }

    public static void main(String[] args) throws Exception { System.out.println("digest " + run()); }
}
