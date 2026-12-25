import java.io.InputStream;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.TreeSet;
import java.util.function.Function;
import java.util.function.Supplier;

/** Classes find each other through the loader that has defined them. */
public class TestLoaderResolution {
    /** Defines LoaderResolutionX and the classes in it itself. */
    public static class Own extends ClassLoader {
        public final String id;
        final List<String> asked = new ArrayList<>();
        String hidden = "none";
        Own(String id) { super(id, TestLoaderResolution.class.getClassLoader()); this.id = id; }
        @Override protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            if (!name.startsWith("LoaderResolutionX")) return super.loadClass(name, resolve);
            asked.add(name.substring(name.indexOf('$') + 1));
            if (name.endsWith(hidden)) throw new ClassNotFoundException(name + " by " + id);
            Class<?> known = findLoadedClass(name);
            return known != null ? known : define(name);
        }
        Class<?> define(String name) {
            try (InputStream in = TestLoaderResolution.class.getResourceAsStream(name + ".class")) {
                byte[] b = in.readAllBytes();
                return defineClass(name, b, 0, b.length);
            } catch (java.io.IOException e) { throw new RuntimeException(e); }
        }
        boolean knows(String name) { return findLoadedClass("LoaderResolutionX$" + name) != null; }
    }
    static class OwnParallel extends Own {
        static { registerAsParallelCapable(); }
        OwnParallel(String id) { super(id); }
    }

    static Object call(ClassLoader l, String method) throws Exception {
        Method m = l.loadClass("LoaderResolutionX$XMain").getMethod(method);
        try { return m.invoke(null); } catch (InvocationTargetException e) { return e.getCause(); }
    }

    public static String loaders() throws Exception {
        StringBuilder s = new StringBuilder();
        for (Own l : new Own[] { new Own("one"), new OwnParallel("two"), new Own("three") }) {
            s.append(l.knows("XThing")).append(call(l, "run")).append(l.knows("XThing")).append(l.knows("XMissing")).append('\n');
            s.append(call(l, "work")).append(new TreeSet<>(l.asked).size() == l.asked.size()).append('\n');
        }
        return s.append(call(TestLoaderResolution.class.getClassLoader(), "run")).toString();
    }

    public static String missing() throws Exception {
        Own l = new Own("misses");
        l.hidden = "XMissing";
        String s = call(l, "miss").toString();
        l = new Own("child");
        l.hidden = "XMissing";
        try { l.loadClass("LoaderResolutionX$XChild"); } catch (LinkageError e) { s += e + " <- " + e.getCause() + "\n"; }
        l = new Own("twice");
        l.define("LoaderResolutionX$XLate");
        try { l.define("LoaderResolutionX$XLate"); } catch (LinkageError e) { s += e.toString().replaceAll("@[0-9a-f]+", "@") + "\n"; }
        Own own = new Own("order");
        own.loadClass("LoaderResolutionX$XThing");
        return s + own.asked;
    }

    public static void main(String[] args) throws Exception {
        System.out.println(loaders());
        System.out.println(missing());
    }
}

/** The classes of which each loader has its own. */
class LoaderResolutionX {
    interface XFace { default String face() { return "face of " + XMain.loader(getClass()); } }
    static class XBase { String base = "base"; static int count; XBase self() { count++; return this; } }
    static class XThing extends XBase implements XFace {
        static final Object SHARED = new Object();
        XThing next; XThing[] all = new XThing[2];
        XThing() { all[1] = this; }
        @Override XThing self() { super.self(); return this; }
        XThing link(XThing other, XThing[][] more) { next = other; return more[0][0]; }
    }
    static class XError extends RuntimeException { XError(String m) { super(m); } }
    record XRecord(XThing thing, int n, XFace... faces) { }
    enum XEnum { A, B { @Override XThing make() { return null; } }; XThing make() { return new XThing(); } }
    static class XMissing { static int field; static void call() { } }
    static class XChild extends XMissing { }
    static class XLate { }

    public static class XMain {
        static String loader(Class<?> c) { return c.getClassLoader() instanceof TestLoaderResolution.Own own ? own.id : "app"; }

        public static String run() throws Throwable {
            StringBuilder s = new StringBuilder();
            XThing t = new XThing();
            s.append(t.self() == t).append(XBase.count).append(t.face()).append(t.base);
            s.append(t.link(t, new XThing[][] { { t } }) == t.next).append(t.all.getClass() == XThing[].class);
            Object o = t;
            s.append(o instanceof XFace).append(o instanceof XThing[]).append(((XBase) o).base);
            Supplier<XThing> make = XThing::new;
            Function<XThing, XThing> self = XThing::self;
            s.append(loader(self.apply(make.get()).getClass()));
            try { throw new XError("e"); } catch (XError e) { s.append(e.getMessage()).append(loader(e.getClass())); }
            try { Object x = "x"; s.append((XThing) x); } catch (ClassCastException e) { s.append(e.getMessage().contains("app")); }
            XRecord r = new XRecord(t, 3);
            s.append(r.equals(new XRecord(t, 3, r.faces()))).append(r.hashCode() == new XRecord(t, 3, r.faces()).hashCode());
            for (var c : XRecord.class.getRecordComponents()) s.append(c.getName()).append(loader(c.getType())).append(c.getAccessor().getReturnType() == c.getType());
            s.append(loader(XEnum.B.getClass())).append(XEnum.B.getDeclaringClass() == XEnum.class).append(XEnum.valueOf("A").make().base);
            switch (XEnum.B) { case A -> s.append("A"); case B -> s.append("B"); }
            for (Object x : new Object[] { t, r, "s" }) s.append(switch (x) { case XThing q -> "thing"; case XRecord(XThing q, int n, XFace[] f) -> "record" + n; default -> "other"; });

            Method link = XThing.class.getDeclaredMethod("link", XThing.class, XThing[][].class);
            s.append(link).append(loader(link.getReturnType()));
            s.append(link.invoke(t, t, new XThing[][] { { t } }) == t);
            s.append(loader(XThing.class.getDeclaredField("next").getType())).append(XThing.class.getDeclaredField("all").getType() == XThing[].class);
            s.append(XRecord.class.getDeclaredConstructors()[0].getParameterTypes()[0] == XThing.class);
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            var handle = lookup.findVirtual(XThing.class, "link", MethodType.methodType(XThing.class, XThing.class, XThing[][].class));
            s.append((XThing) handle.invokeExact(t, t, new XThing[][] { { t } }) == t);
            var next = lookup.findVarHandle(XThing.class, "next", XThing.class);
            s.append(next.compareAndSet(t, t, (XThing) null)).append((XThing) next.get(t));

            s.append(XThing.class.getName()).append(XThing.class.getSimpleName()).append(new XThing[0].getClass().getName());
            s.append(XThing.class.getDeclaringClass()).append(loader(XThing.class.getSuperclass())).append(loader(XThing.class.getInterfaces()[0]));
            s.append(new Object() { }.getClass().getEnclosingMethod()).append(new Object() { }.getClass().getEnclosingClass() == XMain.class);
            s.append(Class.forName("LoaderResolutionX$XLate").getClassLoader() == XMain.class.getClassLoader());
            s.append(Class.forName("[LLoaderResolutionX$XLate;").getComponentType() == XLate.class);
            return s.toString();
        }

        static void attempt(StringBuilder s, Runnable r) {
            try { r.run(); s.append("fine"); } catch (LinkageError e) { s.append(e).append(" <- ").append(e.getCause()); }
            s.append('\n');
        }
        public static String miss() {
            StringBuilder s = new StringBuilder();
            for (int i = 0; i < 3; i++) {
                attempt(s, () -> new XMissing());
                attempt(s, () -> XMissing.call());
                attempt(s, () -> XMissing.field++);
                attempt(s, () -> { Object o = new XMissing[1]; });
                attempt(s, () -> { Object o = XMissing.class; });
                attempt(s, () -> new XChild());
            }
            return s.toString();
        }
        /** Often enough for the compilers. */
        public static int work() {
            XThing t = new XThing();
            int n = 0;
            for (int i = 0; i < 200_000; i++) {
                Object o = i % 3 == 0 ? new XThing() : t;
                if (o instanceof XThing x && x.self().all[1] == x) n++;
                try { if (i % 1000 == 0) throw new XError("x"); } catch (XError e) { n += e.getMessage().length(); }
                t.next = (XThing) o;
            }
            return n + (t.next.self() instanceof XFace ? 1 : 0);
        }
    }
}
