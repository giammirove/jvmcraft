import java.io.*;
import java.nio.file.*;

/// What FileInputStream does itself for regular files: it asks for their length and its position in them.
public class StreamPositions {
    public static void main(String[] args) throws Exception {
        Path file = Files.createTempFile("positions", null);
        try {
            Files.write(file, "0123456789".getBytes());
            try (var in = new FileInputStream(file.toFile())) {
                System.out.println(in.skip(3) + " " + new String(in.readNBytes(2)) + " " + new String(in.readAllBytes()) + " " + in.readAllBytes().length);
            }
            try (var in = new FileInputStream(file.toFile()); var out = new FileOutputStream(file + ".2")) {
                in.read();
                System.out.println(in.transferTo(out) + " " + Files.readString(Path.of(file + ".2")));
            }
            try (var in = new FileInputStream("/proc/self/stat")) { // a regular file without a length
                System.out.println(in.readAllBytes().length > 0);
            }
            // copy_file_range can't copy this one.
            Files.copy(Path.of("/proc/self/environ"), Path.of(file + ".3"));
            System.out.println(Files.mismatch(Path.of("/proc/self/environ"), Path.of(file + ".3")));
            var closed = new FileInputStream(file.toFile());
            closed.close();
            try { closed.readAllBytes(); } catch (IOException e) { System.out.println(e); }
            var random = new RandomAccessFile(file.toFile(), "r");
            System.out.println(random.length());
            random.close();
            try { random.length(); } catch (IOException e) { System.out.println(e); }
        } finally {
            Files.delete(file);
            Files.deleteIfExists(Path.of(file + ".2"));
            Files.deleteIfExists(Path.of(file + ".3"));
        }
    }
}
