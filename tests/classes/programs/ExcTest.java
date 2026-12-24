import java.nio.file.*;
import java.io.*;
public class ExcTest {
    public static void main(String[] args) throws Exception {
        try {
            Files.newInputStream(Paths.get("nonexistent_file_xyz.txt"));
        } catch (Throwable t) {
            System.out.println("Caught: " + t.getClass().getName());
        }
        System.out.println("OK");
    }
}
