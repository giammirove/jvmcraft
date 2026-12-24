import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.nio.ByteOrder;

/**
 * Tests VarHandle byte array views — the ByteArrayAsInts/Longs/Shorts paths.
 * Based on OpenJDK VarHandleTestByteArrayAsInt/Long/Short patterns.
 */
public class TestSlotVarHandleByteArray {

    static final VarHandle VH_INT = MethodHandles.byteArrayViewVarHandle(int[].class, ByteOrder.BIG_ENDIAN);
    static final VarHandle VH_LONG = MethodHandles.byteArrayViewVarHandle(long[].class, ByteOrder.BIG_ENDIAN);
    static final VarHandle VH_SHORT = MethodHandles.byteArrayViewVarHandle(short[].class, ByteOrder.BIG_ENDIAN);

    // Basic get/set int
    public static int testGetSetInt() {
        byte[] ba = new byte[8];
        VH_INT.set(ba, 0, 0x01020304);
        int val = (int) VH_INT.get(ba, 0);
        if (val != 0x01020304) return -1;
        // Verify bytes are big-endian
        if (ba[0] != 0x01 || ba[1] != 0x02 || ba[2] != 0x03 || ba[3] != 0x04) return -2;
        // Set at offset 4
        VH_INT.set(ba, 4, 0x0A0B0C0D);
        int val2 = (int) VH_INT.get(ba, 4);
        if (val2 != 0x0A0B0C0D) return -3;
        return 1;
    }

    // Basic get/set long
    public static int testGetSetLong() {
        byte[] ba = new byte[16];
        VH_LONG.set(ba, 0, 0x0102030405060708L);
        long val = (long) VH_LONG.get(ba, 0);
        if (val != 0x0102030405060708L) return -1;
        // Verify bytes are big-endian
        if (ba[0] != 0x01 || ba[1] != 0x02 || ba[2] != 0x03 || ba[3] != 0x04) return -2;
        if (ba[4] != 0x05 || ba[5] != 0x06 || ba[6] != 0x07 || ba[7] != 0x08) return -3;
        // Set at offset 8
        VH_LONG.set(ba, 8, 0xFEDCBA9876543210L);
        long val2 = (long) VH_LONG.get(ba, 8);
        if (val2 != 0xFEDCBA9876543210L) return -4;
        return 1;
    }

    // Basic get/set short
    public static int testGetSetShort() {
        byte[] ba = new byte[8];
        VH_SHORT.set(ba, 0, (short) 0x0102);
        short val = (short) VH_SHORT.get(ba, 0);
        if (val != 0x0102) return -1;
        if (ba[0] != 0x01 || ba[1] != 0x02) return -2;
        VH_SHORT.set(ba, 2, (short) 0x0A0B);
        short val2 = (short) VH_SHORT.get(ba, 2);
        if (val2 != 0x0A0B) return -3;
        return 1;
    }

    // Array VarHandle set/get (int[])
    public static int testArrayVarHandle() {
        int[] arr = new int[4];
        VarHandle vh = MethodHandles.arrayElementVarHandle(int[].class);
        vh.set(arr, 0, 42);
        vh.set(arr, 1, 99);
        vh.set(arr, 3, -1);
        int v0 = (int) vh.get(arr, 0);
        int v1 = (int) vh.get(arr, 1);
        int v3 = (int) vh.get(arr, 3);
        if (v0 != 42) return -1;
        if (v1 != 99) return -2;
        if (v3 != -1) return -3;
        return 1;
    }

    // Array CAS
    public static int testArrayCAS() {
        int[] arr = new int[] { 10, 20, 30 };
        VarHandle vh = MethodHandles.arrayElementVarHandle(int[].class);
        boolean ok = vh.compareAndSet(arr, 1, 20, 99);
        if (!ok) return -1;
        if (arr[1] != 99) return -2;
        // Should fail: expected doesn't match
        boolean fail = vh.compareAndSet(arr, 1, 20, 0);
        if (fail) return -3;
        if (arr[1] != 99) return -4;
        return 1;
    }

    // Object array VarHandle
    public static int testObjectArrayVarHandle() {
        Object[] arr = new Object[3];
        VarHandle vh = MethodHandles.arrayElementVarHandle(Object[].class);
        Object a = "hello";
        Object b = "world";
        vh.set(arr, 0, a);
        vh.set(arr, 2, b);
        Object r0 = vh.get(arr, 0);
        Object r1 = vh.get(arr, 1);
        Object r2 = vh.get(arr, 2);
        if (r0 != a) return -1;
        if (r1 != null) return -2;
        if (r2 != b) return -3;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testGetSetInt: " + testGetSetInt());
        System.out.println("testGetSetLong: " + testGetSetLong());
        System.out.println("testGetSetShort: " + testGetSetShort());
        System.out.println("testArrayVarHandle: " + testArrayVarHandle());
        System.out.println("testArrayCAS: " + testArrayCAS());
        System.out.println("testObjectArrayVarHandle: " + testObjectArrayVarHandle());
    }
}
