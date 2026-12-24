import java.io.IOException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.*;
import java.lang.reflect.Modifier;
import java.util.*;
import java.util.stream.*;
import javax.tools.*;

/**
 * CompileMauve SOURCES CLASSES RUNNER NAMES: compiles the tests of Mauve for the packages java.*, but
 * for java.awt. Those that this JDK has no more classes for are left out. NAMES gets the tests.
 */
public class CompileMauve {
    static List<Path> files(Path root, String end) throws IOException {
        try (var all = Files.walk(root)) { return all.filter(p -> p.toString().endsWith(end)).sorted().toList(); }
    }

    public static void main(String[] args) throws Exception {
        Path sources = Path.of(args[0]), classes = Path.of(args[1]);
        // The class with the directories, which its template is for.
        Path config = Files.createDirectories(classes.resolve("config")).resolve("config.java");
        Files.writeString(config, Files.readString(sources.resolve("gnu/testlet/config.java.in"))
            .replace("@SRCDIR@", sources.toString()).replace("@TMPDIR@", "tmp").replace("@CHECK_FILE_SEPARATOR@", "/")
            .replace("@CHECK_PATH_SEPARATOR@", ":").replaceAll("@[A-Z_]*@", ""));
        Set<Path> files = files(sources.resolve("gnu/testlet"), ".java").stream().filter(p -> {
            String name = sources.relativize(p).toString();
            return name.matches("gnu/testlet/[^/]*") || name.startsWith("gnu/testlet/java/") && !name.startsWith("gnu/testlet/java/awt/");
        }).collect(Collectors.toCollection(TreeSet::new));
        files.add(config);
        files.add(Path.of(args[2]));
        int all = files.size();
        JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
        try (var manager = compiler.getStandardFileManager(null, null, null)) {
            while (true) {
                Set<Path> wrong = new HashSet<>();
                DiagnosticListener<JavaFileObject> listener = d -> {
                    if (d.getKind() == Diagnostic.Kind.ERROR && d.getSource() != null) wrong.add(Path.of(d.getSource().toUri()));
                };
                var options = List.of("-d", classes.toString(), "-cp", classes.toString(), "-nowarn", "-proc:none", "-implicit:none",
                    "-Xmaxerrs", "100000", "-encoding", "ISO-8859-1");
                if (compiler.getTask(null, manager, listener, options, null, manager.getJavaFileObjectsFromPaths(files)).call()) break;
                if (!files.removeAll(wrong)) throw new IllegalStateException("javac fails, but not for a file");
            }
        }
        List<String> names = new ArrayList<>();
        try (var loader = new URLClassLoader(new URL[] {classes.toUri().toURL()})) {
            Class<?> testlet = loader.loadClass("gnu.testlet.Testlet");
            for (Path file : files(classes.resolve("gnu/testlet/java"), ".class")) {
                String name = classes.relativize(file).toString().replace('/', '.').replaceAll("\\.class$", "");
                try {
                    Class<?> c = Class.forName(name, false, loader);
                    if (!testlet.isAssignableFrom(c) || Modifier.isAbstract(c.getModifiers())) continue;
                    c.getDeclaredConstructor();
                    names.add(name);
                } catch (NoSuchMethodException | LinkageError e) {
                    // Not a test, but a part of one.
                }
            }
        }
        Files.write(Path.of(args[3]), names);
        System.out.println(files.size() + " of " + all + " files compiled, " + names.size() + " tests");
    }
}
