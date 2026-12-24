import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.ByteOrder;

public class TestForeignMemorySegment {
    public static void main(String[] args) {
        Arena arena = Arena.ofConfined();
        MemorySegment segment = arena.allocate(16);
        segment.set(ValueLayout.JAVA_BYTE, 0, (byte) 7);
        segment.set(ValueLayout.JAVA_BYTE, 1, (byte) 0);
        if (segment.get(ValueLayout.JAVA_BYTE, 0) != 7) {
            throw new AssertionError("byte read failed");
        }
        if (segment.get(ValueLayout.JAVA_LONG, 0) != 7L) {
            throw new AssertionError("long read failed");
        }
        if (segment.get(ValueLayout.JAVA_LONG.withOrder(ByteOrder.BIG_ENDIAN), 0)
                != 0x0700000000000000L) {
            throw new AssertionError("big endian long read failed");
        }
        try {
            segment.set(ValueLayout.JAVA_BYTE, 16, (byte) 1);
            throw new AssertionError("out of bounds write succeeded");
        } catch (IndexOutOfBoundsException expected) {
        }
        arena.close();
        try {
            segment.get(ValueLayout.JAVA_BYTE, 0);
            throw new AssertionError("closed segment read succeeded");
        } catch (IllegalStateException expected) {
        }
        System.out.println("foreign memory segment OK");
    }
}
