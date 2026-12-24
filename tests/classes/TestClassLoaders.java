import java.io.InputStream;
import java.util.*;

/** Which loader has a class, and which names each one finds. */
public class TestClassLoaders {
    static class Init { static { System.out.println("Init initialized"); } }

    static class Own extends ClassLoader {
        Own(ClassLoader parent) { super("own", parent); }
        @Override protected Class<?> findClass(String name) throws ClassNotFoundException {
            System.out.println("Own.findClass " + name);
            if (!name.equals("TestClassLoaders$Payload")) throw new ClassNotFoundException(name);
            try (InputStream in = TestClassLoaders.class.getResourceAsStream("TestClassLoaders$Payload.class")) {
                byte[] b = in.readAllBytes();
                return defineClass(name, b, 0, b.length);
            } catch (java.io.IOException e) { throw new ClassNotFoundException(name, e); }
        }
    }
    public static class Payload { public static int count; public Payload() { count++; } }

    static String of(ClassLoader l) { return l == null ? "boot" : l.getName() + " " + l.getClass().getName(); }
    interface Body { Object run() throws Throwable; }
    /** Without identity hash codes. */
    static void print(String s) { System.out.println(s.replaceAll("@[0-9a-f]+", "@")); }
    static void show(String what, Body body) {
        try {
            Object r = body.run();
            print(what + ": " + (r instanceof Class<?> c ? c + " by " + of(c.getClassLoader()) + " in " + c.getModule() : r));
        } catch (Throwable t) { print(what + ": " + t + " cause " + t.getCause()); }
    }

    public static void main(String[] args) throws Throwable {
        ClassLoader app = ClassLoader.getSystemClassLoader(), platform = ClassLoader.getPlatformClassLoader();
        System.out.println(of(app) + " / " + of(platform) + " / " + of(app.getParent()) + " / " + of(platform.getParent()));
        String[] names = {"java.lang.String", "java.sql.Connection", "com.sun.tools.javac.Main", "jdk.internal.misc.Unsafe", "TestClassLoaders", "TestClassLoaders$Init",
            "java.lang.Nothing", "nothing.Here", "Nothing", "int", "[I", "[Ljava.lang.String;", "[LTestClassLoaders;", "java/lang/String", "", "sun.util.resources.cldr.provider.CLDRLocaleDataMetaInfo"};
        for (String n : names) {
            show("app.loadClass " + n, () -> app.loadClass(n));
            show("platform.loadClass " + n, () -> platform.loadClass(n));
            show("forName " + n, () -> Class.forName(n, false, app));
            show("forName platform " + n, () -> Class.forName(n, false, platform));
            show("forName boot " + n, () -> Class.forName(n, false, null));
        }
        System.out.println("not initialized yet");
        show("forName(name)", () -> Class.forName("TestClassLoaders$Init"));
        for (String m : new String[]{"java.base", "java.sql", "jdk.compiler", "jdk.localedata"}) {
            Module module = ModuleLayer.boot().findModule(m).orElse(null);
            System.out.println("module " + module);
            if (module == null) continue;
            System.out.println(of(module.getClassLoader()));
            for (String n : new String[]{"java.lang.String", "java.sql.Connection", "com.sun.tools.javac.Main", "sun.util.resources.cldr.provider.CLDRLocaleDataMetaInfo", "java.lang.Nothing", "TestClassLoaders", "sun.util.resources.ext.CurrencyNames_de_DE"})
                show(m + " forName " + n, () -> Class.forName(module, n));
        }
        show("unnamed", () -> Class.forName(app.getUnnamedModule(), "TestClassLoaders"));
        show("unnamed missing", () -> Class.forName(app.getUnnamedModule(), "Nothing"));
        Own own = new Own(app), orphan = new Own(null);
        show("own", () -> own.loadClass("TestClassLoaders$Payload"));
        show("own missing", () -> own.loadClass("Missing"));
        Class<?>[] c = new Class<?>[1];
        show("orphan", () -> c[0] = orphan.loadClass("TestClassLoaders$Payload"));
        show("orphan again", () -> orphan.loadClass("TestClassLoaders$Payload") == c[0]);
        show("another class of that name", () -> c[0] != null && c[0] != Payload.class);
        show("orphan String", () -> orphan.loadClass("java.lang.String") == String.class);
        show("orphan array", () -> Class.forName("[LTestClassLoaders$Payload;", false, orphan));
        show("instances", () -> { Object o = c[0].getConstructor().newInstance(); new Payload(); return o instanceof Payload; });
        show("counts", () -> c[0].getField("count").getInt(null) + " " + Payload.count);
        show("defined twice", () -> orphan.findClass("TestClassLoaders$Payload"));
        show("packages", () -> { List<String> l = new ArrayList<>(); for (Package p : own.getDefinedPackages()) l.add(p.getName()); return l; });
        show("resource", () -> app.getResource("java/lang/String.class"));
        show("resource stream", () -> Object.class.getResourceAsStream("String.class") != null);
        show("services", () -> { TreeSet<String> s = new TreeSet<>(); for (var p : ServiceLoader.load(java.nio.file.spi.FileSystemProvider.class)) s.add(p.getClass().getName()); return s; });
        for (Locale l : new Locale[]{Locale.ROOT, Locale.US, Locale.GERMANY, Locale.JAPAN})
            show("currency " + l, () -> Currency.getInstance("EUR").getDisplayName(l) + " " + java.text.NumberFormat.getCurrencyInstance(l).format(1234.5) + " " + java.time.DayOfWeek.MONDAY.getDisplayName(java.time.format.TextStyle.FULL, l));
    }
}
