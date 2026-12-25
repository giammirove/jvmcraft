import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

/** A class that isn't there is a NoClassDefFoundError, the same each time, wherever it is used. */
public class TestMissingClasses {
    static class Gone { static int x; static void f() { } }
    static class Child extends Gone { }

    static class User {
        static void attempt(Runnable r) {
            try { r.run(); System.out.println("fine"); } catch (Throwable e) { System.out.println(e + " <- " + e.getCause()); }
        }
        static Gone field;
        static Gone method(Gone g) { return g; }
        public static void run() {
            for (int i = 0; i < 2; i++) {
                attempt(() -> new Gone());
                attempt(() -> Gone.f());
                attempt(() -> { int y = Gone.x; });
                attempt(() -> { Object o = new Gone[1]; });
                attempt(() -> { Object o = new Gone[1][1]; });
                attempt(() -> { Object o = Gone.class; });
                attempt(() -> { Object o = (Gone) (Object) "x"; });
                attempt(() -> { boolean o = (Object) "x" instanceof Gone; });
                attempt(() -> new Child());
                attempt(() -> { try { throw new RuntimeException("r"); } catch (RuntimeException e) { throw e; } });
                attempt(() -> User.class.getDeclaredMethods());
                attempt(() -> User.class.getDeclaredFields());
            }
        }
    }

    public static void main(String[] args) throws Exception {
        // Without Gone.
        Path all = Files.createTempDirectory("missing");
        try {
            for (String name : List.of("User", "Child")) copy(all, name);
            for (int i = 0; ; i++) if (!copy(all, "User$" + (i + 1))) break;
            try (var loader = new java.net.URLClassLoader(new java.net.URL[] { all.toUri().toURL() }, null)) {
                var run = loader.loadClass("TestMissingClasses$User").getMethod("run");
                run.setAccessible(true);
                run.invoke(null);
            }
        } finally {
            try (var files = Files.list(all)) { for (Path f : files.toList()) Files.delete(f); }
            Files.delete(all);
        }
    }

    static boolean copy(Path to, String name) throws Exception {
        String file = "TestMissingClasses$" + name + ".class";
        try (var in = TestMissingClasses.class.getResourceAsStream(file)) {
            if (in == null) return false;
            Files.copy(in, to.resolve(file));
            return true;
        }
    }
}
