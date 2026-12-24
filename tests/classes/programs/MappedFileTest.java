import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.MappedByteBuffer;
import java.nio.ReadOnlyBufferException;
import java.nio.channels.FileChannel;
import java.nio.channels.FileChannel.MapMode;
import java.nio.channels.NonWritableChannelException;
import java.nio.file.*;

/** What is written to a mapped file is in the file, unless it is mapped as PRIVATE. */
public class MappedFileTest {
    static String text(Path file) throws IOException { return Files.readString(file).replace('\0', '.'); }

    public static void main(String[] args) throws Exception {
        Path file = Files.createTempFile("mapped", null);
        try {
            try (var f = new RandomAccessFile(file.toFile(), "rw"); FileChannel channel = f.getChannel()) {
                MappedByteBuffer shared = channel.map(MapMode.READ_WRITE, 0, 16);
                System.out.println("size " + channel.size());
                shared.put("hello".getBytes());
                shared.force();
                System.out.println("shared " + text(file));

                MappedByteBuffer own = channel.map(MapMode.PRIVATE, 0, 16);
                own.put(0, (byte) 'J');
                System.out.println("private " + (char) own.get(0) + " " + (char) shared.get(0) + " " + text(file));

                MappedByteBuffer read = channel.map(MapMode.READ_ONLY, 0, 16);
                channel.write(ByteBuffer.wrap("world".getBytes()), 6);
                System.out.println("written to the file " + (char) read.get(6) + " " + (char) shared.get(6));
                try { read.put(0, (byte) 1); } catch (ReadOnlyBufferException e) { System.out.println(e); }

                // Not from the start of a page.
                MappedByteBuffer part = channel.map(MapMode.READ_WRITE, 5000, 10000);
                part.put(9999, (byte) '!');
                part.force(9000, 1000);
                System.out.println("part " + channel.size() + " " + Files.readAllBytes(file)[14999]);
                part.load();
                System.out.println("loaded " + part.isLoaded());
            }
            try (FileChannel channel = FileChannel.open(file, StandardOpenOption.READ)) {
                System.out.println((char) channel.map(MapMode.READ_ONLY, 0, 5).get(4));
                channel.map(MapMode.READ_WRITE, 0, 5);
            } catch (NonWritableChannelException e) {
                System.out.println(e);
            }
            try (FileChannel channel = FileChannel.open(Path.of("/dev/null"), StandardOpenOption.READ)) {
                channel.map(MapMode.READ_ONLY, 0, 5);
            } catch (IOException e) {
                System.out.println(e);
            }
        } finally {
            Files.delete(file);
        }
    }
}
