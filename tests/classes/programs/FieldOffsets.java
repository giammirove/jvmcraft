import java.lang.reflect.Field;

public class FieldOffsets {
    public static void main(String[] args) throws Exception {
        // Get Unsafe
        Field f = Class.forName("jdk.internal.misc.Unsafe").getDeclaredField("theUnsafe");
        f.setAccessible(true);
        Object unsafe = f.get(null);
        java.lang.reflect.Method ofo = unsafe.getClass().getMethod("objectFieldOffset", Class.class, String.class);

        // Buffer fields
        long mark = (long) ofo.invoke(unsafe, java.nio.Buffer.class, "mark");
        long position = (long) ofo.invoke(unsafe, java.nio.Buffer.class, "position");
        long limit = (long) ofo.invoke(unsafe, java.nio.Buffer.class, "limit");
        long capacity = (long) ofo.invoke(unsafe, java.nio.Buffer.class, "capacity");
        long address = (long) ofo.invoke(unsafe, java.nio.Buffer.class, "address");
        System.out.println("Buffer.mark=" + mark);
        System.out.println("Buffer.position=" + position);
        System.out.println("Buffer.limit=" + limit);
        System.out.println("Buffer.capacity=" + capacity);
        System.out.println("Buffer.address=" + address);

        // AQS fields
        long state = (long) ofo.invoke(unsafe, 
            Class.forName("java.util.concurrent.locks.AbstractQueuedSynchronizer"), "state");
        long head = (long) ofo.invoke(unsafe, 
            Class.forName("java.util.concurrent.locks.AbstractQueuedSynchronizer"), "head");
        long tail = (long) ofo.invoke(unsafe, 
            Class.forName("java.util.concurrent.locks.AbstractQueuedSynchronizer"), "tail");
        System.out.println("AQS.state=" + state);
        System.out.println("AQS.head=" + head);
        System.out.println("AQS.tail=" + tail);

        // ConcurrentHashMap
        long sizeCtl = (long) ofo.invoke(unsafe, 
            java.util.concurrent.ConcurrentHashMap.class, "sizeCtl");
        long transferIndex = (long) ofo.invoke(unsafe, 
            java.util.concurrent.ConcurrentHashMap.class, "transferIndex");
        System.out.println("CHM.sizeCtl=" + sizeCtl);
        System.out.println("CHM.transferIndex=" + transferIndex);

        // Thread
        long tid = (long) ofo.invoke(unsafe, Thread.class, "tid");
        System.out.println("Thread.tid=" + tid);

        System.out.println("DONE");
    }
}
