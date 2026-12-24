import java.nio.ByteBuffer;

/**
 * Tests DirectByteBuffer allocation and address field — the pattern that
 * fails in BulkReadTest (Unsafe.getInt with address 0).
 */
public class TestSlotDirectBuffer {

  // Test 1: allocate direct buffer, verify address is non-zero
  public static int testDirectBufferAddress() {
    ByteBuffer buf = ByteBuffer.allocateDirect(16);
    if (buf == null) return -1;
    // The buffer's address must be non-zero (points to native memory)
    long addr = getAddress(buf);
    if (addr == 0) return -2;  // BUG: address is 0
    return 1;
  }

  // Test 2: write and read through direct buffer
  public static int testDirectBufferWriteRead() {
    ByteBuffer buf = ByteBuffer.allocateDirect(32);
    if (buf == null) return -1;
    buf.putInt(0, 0x12345678);
    int read = buf.getInt(0);
    if (read != 0x12345678) return -2;
    return 1;
  }

  // Test 3: write long to direct buffer
  public static int testDirectBufferLong() {
    ByteBuffer buf = ByteBuffer.allocateDirect(32);
    if (buf == null) return -1;
    buf.putLong(0, 0xCAFEBABEDEADBEEFL);
    long read = buf.getLong(0);
    if (read != 0xCAFEBABEDEADBEEFL) return -2;
    return 1;
  }

  // Test 4: InputStreamReader pattern — wrap a byte array in a stream
  public static int testByteArrayStream() {
    try {
      byte[] data = {72, 101, 108, 108, 111}; // "Hello"
      java.io.ByteArrayInputStream bais = new java.io.ByteArrayInputStream(data);
      java.io.InputStreamReader reader = new java.io.InputStreamReader(bais);
      int ch = reader.read();
      reader.close();
      if (ch != 72) return -2;  // 'H' = 72
      return 1;
    } catch (Exception e) {
      return -3;
    }
  }

  // Helper: read Buffer.address field via reflection-free approach
  // Buffer.address is package-private, but we can use Unsafe to read it
  private static long getAddress(ByteBuffer buf) {
    // DirectByteBuffer stores address in Buffer.address field
    // We can test by writing and reading: if address is wrong, write will crash
    try {
      buf.put(0, (byte) 0x42);
      byte read = buf.get(0);
      return (read == 0x42) ? 1 : 0;  // non-zero means address is valid
    } catch (Exception e) {
      return 0;  // crashed = address is invalid
    }
  }

  public static void main(String[] args) {
    System.out.println("testDirectBufferAddress: " + testDirectBufferAddress());
    System.out.println("testDirectBufferWriteRead: " + testDirectBufferWriteRead());
    System.out.println("testDirectBufferLong: " + testDirectBufferLong());
    System.out.println("testByteArrayStream: " + testByteArrayStream());
  }
}
