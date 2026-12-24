import java.io.*; import java.nio.file.*; import java.nio.*; import java.nio.channels.*; import java.util.*;

public class FilesTest {
  static String at;
  static void t(String n, java.util.concurrent.Callable<?> c){ try { System.out.println(n + " = " + String.valueOf(c.call()).replace(at, "AT")); } catch(Throwable e){ System.out.println(n + " ! " + e.toString().replace(at, "AT")); } }
  public static void main(String[] a) throws Exception {
    at = Files.createTempDirectory("FilesTest").toString();
    t("mkdirs", () -> new File(at + "/a/b").mkdirs()); t("isDir", () -> new File(at + "/a").isDirectory());
    t("raf", () -> { try (var r = new RandomAccessFile(at + "/x.log","rw")) { r.write(new byte[100]); r.seek(50); r.write(7); return r.length(); } });
    t("dirs", () -> Files.createDirectories(Path.of(at + "/c/d/e")));
    t("dirs again", () -> Files.createDirectories(Path.of(at + "/c/d/e")));
    t("write", () -> Files.writeString(Path.of(at + "/t.txt"), "hello\n"));
    t("append", () -> Files.writeString(Path.of(at + "/t.txt"), "more\n", StandardOpenOption.APPEND));
    t("read", () -> Files.readString(Path.of(at + "/t.txt")).length());
    t("missing", () -> Files.readString(Path.of(at + "/nope/t.txt")));
    t("new again", () -> Files.createFile(Path.of(at + "/t.txt")));
    t("move", () -> Files.move(Path.of(at + "/t.txt"), Path.of(at + "/u.txt"), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE));
    t("copy", () -> Files.copy(Path.of(at + "/u.txt"), Path.of(at + "/v.txt")));
    t("list", () -> { try (var s = Files.walk(Path.of(at))) { return s.map(Path::toString).sorted().toList(); } });
    t("not empty", () -> { Files.delete(Path.of(at)); return 1; });
    t("lock", () -> { try (var c = FileChannel.open(Path.of(at + "/session.lock"), StandardOpenOption.CREATE, StandardOpenOption.WRITE)) { c.write(ByteBuffer.wrap(new byte[]{1,2,3})); c.force(true); var l = c.tryLock(); return l != null && l.isValid(); } });
    t("truncate", () -> { try (var c = FileChannel.open(Path.of(at + "/x.log"), StandardOpenOption.READ, StandardOpenOption.WRITE)) { c.position(200); c.write(ByteBuffer.wrap(new byte[10])); c.truncate(150); return c.size()+" "+c.map(FileChannel.MapMode.READ_ONLY,0,150).get(50); } });
    t("attrs", () -> { var m = Files.readAttributes(Path.of(at + "/u.txt"), java.nio.file.attribute.PosixFileAttributes.class); return m.size()+" "+m.isRegularFile()+" "+m.permissions(); });
    t("time", () -> { Files.setLastModifiedTime(Path.of(at + "/u.txt"), java.nio.file.attribute.FileTime.fromMillis(1000000)); return Files.getLastModifiedTime(Path.of(at + "/u.txt")).toMillis(); });
    t("temp", () -> { Path p = Files.createTempFile("ab", ".x"); Files.delete(p); return Files.exists(p); });
    t("real", () -> Path.of(at + "/a/../u.txt").toRealPath().getFileName());
    t("delete", () -> { try (var s = Files.walk(Path.of(at))) { for (Path p : s.sorted(Comparator.reverseOrder()).toList()) Files.delete(p); } return Files.exists(Path.of(at)); });
    t("space", () -> Files.getFileStore(Path.of(".")).getUsableSpace() > 0);
    t("zip", () -> { new File(at).mkdir(); try (var z = new java.util.zip.ZipOutputStream(new FileOutputStream(at + "/q.zip"))) { z.putNextEntry(new java.util.zip.ZipEntry("a")); z.write(new byte[1000]); } try (var z = new java.util.zip.ZipFile(at + "/q.zip")) { return z.getEntry("a").getSize(); } });
    t("rm", () -> new File(at + "/q.zip").delete() && new File(at).delete());
  }
}
