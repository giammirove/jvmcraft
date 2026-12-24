import java.nio.ByteBuffer;

public class UnsafeFieldTest {
    public static void main(String[] args) throws Exception {
        // Allocate a direct ByteBuffer (creates DirectByteBuffer internally)
        ByteBuffer buf = ByteBuffer.allocateDirect(100);
        buf.position(42);
        buf.limit(80);
        
        System.out.println("position=" + buf.position());
        System.out.println("limit=" + buf.limit());
        System.out.println("capacity=" + buf.capacity());
        System.out.println("DONE");
    }
}
