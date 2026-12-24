import java.io.IOException;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.channels.*;
import java.nio.file.*;
import java.util.Arrays;

/** Several buffers at once through a socket, and what a channel says when the system refuses. */
public class ChannelErrorsTest {
    public static void main(String[] args) throws Exception {
        try (ServerSocketChannel server = ServerSocketChannel.open().bind(new InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0));
             SocketChannel client = SocketChannel.open(server.getLocalAddress()); SocketChannel other = server.accept()) {
            System.out.println(client.write(new ByteBuffer[] { ByteBuffer.wrap("one ".getBytes()), ByteBuffer.wrap("two".getBytes()) }));
            ByteBuffer[] parts = { ByteBuffer.allocate(3), ByteBuffer.allocate(4) };
            while (parts[1].hasRemaining()) other.read(parts);
            for (ByteBuffer part : parts) System.out.println(Arrays.toString(part.array()));
            other.configureBlocking(false);
            System.out.println(other.read(ByteBuffer.allocate(1)));
            ByteBuffer much = ByteBuffer.allocateDirect(1 << 20);
            int n;
            do { much.clear(); n = other.write(much); } while (n > 0);
            System.out.println("full: " + n);
        }
        for (ByteBuffer[] data : new ByteBuffer[][] { { ByteBuffer.allocate(10) }, { ByteBuffer.allocate(1), ByteBuffer.allocate(2) } }) {
            try (FileChannel full = FileChannel.open(Path.of("/dev/full"), StandardOpenOption.WRITE)) {
                System.out.println(full.write(data));
            } catch (IOException e) { System.out.println(e); }
        }
        try (FileChannel folder = FileChannel.open(Path.of("/"), StandardOpenOption.READ)) {
            System.out.println(folder.read(ByteBuffer.allocate(10)));
        } catch (IOException e) { System.out.println(e); }
    }
}
