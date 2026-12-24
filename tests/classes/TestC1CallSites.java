import java.io.IOException;
import java.io.Serializable;
import java.lang.invoke.*;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntUnaryOperator;

/** Call sites whose target changes, and handles that aren't constants to methods that the receiver selects. */
public class TestC1CallSites {
    static final MethodHandles.Lookup LOOKUP = MethodHandles.lookup();
    static final List<CallSite> SITES = new ArrayList<>();
    static int bootstraps;
    /** For main: a JVM in a unit test has no System.out. */
    static boolean verbose;
    static void log(String line) { if (verbose) System.out.println(line); }

    /** Its call sites use Bootstrap instead of StringConcatFactory: see redirected(). */
    static class Sites {
        static String mutable(int x) { return "mutable" + x; }
        static String isVolatile(int x) { return "volatile" + x; }
        static String constant(int x) { return "constant" + x; }
        static String wide(long a, double b, int c, Object d) { return "wide" + a + b + c + d; }
        static String fails(int x) { return "fails" + x; }
        static String isNull(int x) { return "null" + x; }
        static String otherType(int x) { return "other" + x; }
        static String all(int x) { return mutable(x) + '|' + isVolatile(x) + '|' + constant(x); }
    }

    public static class Bootstrap {
        public static CallSite makeConcatWithConstants(MethodHandles.Lookup lookup, String name, MethodType type, String recipe, Object... constants) throws Throwable {
            bootstraps++;
            if (type.parameterCount() == 3 && type.parameterType(0) == String.class) return StringConcatFactory.makeConcatWithConstants(lookup, name, type, recipe, constants);
            String kind = recipe.replaceAll("[^a-z]", "");
            CallSite site = switch (kind) {
                case "mutable" -> new MutableCallSite(target("one"));
                case "volatile" -> new VolatileCallSite(target("one"));
                case "constant" -> new ConstantCallSite(target("one"));
                case "wide" -> new MutableCallSite(LOOKUP.findStatic(TestC1CallSites.class, "wideTarget", type.changeParameterType(3, Object.class)).asType(type));
                case "fails" -> throw new IOException("no site");
                case "null" -> null;
                default -> new ConstantCallSite(MethodHandles.constant(int.class, 1));
            };
            SITES.add(site);
            return site;
        }
    }

    static MethodHandle target(String name) throws ReflectiveOperationException {
        return LOOKUP.findStatic(TestC1CallSites.class, name, MethodType.methodType(String.class, int.class));
    }
    static String one(int x) { return "one" + (x & 3); }
    static String two(int x) { return "two" + (x & 7); }
    static String throwing(int x) { if (x % 100 == 99) throw new IllegalStateException("at " + x); return "ok"; }
    static String wideTarget(long a, double b, int c, Object d) { return a + "/" + b + "/" + c + "/" + d; }

    /** Of Sites. A JVM in a unit test has no class path to find it in. */
    static byte[] sitesClass;
    static byte[] redirected() {
        String from = "java/lang/invoke/StringConcatFactory", to = "TestC1CallSites$Bootstrap";
        byte[] bytes = sitesClass;
        byte[] old = constant(from), wanted = constant(to);
        for (int i = 0; ; i++) {
            if (!java.util.Arrays.equals(bytes, i, i + old.length, old, 0, old.length)) continue;
            byte[] result = new byte[bytes.length - old.length + wanted.length];
            System.arraycopy(bytes, 0, result, 0, i);
            System.arraycopy(wanted, 0, result, i, wanted.length);
            System.arraycopy(bytes, i + old.length, result, i + wanted.length, bytes.length - i - old.length);
            return result;
        }
    }
    static byte[] constant(String s) {
        byte[] text = s.getBytes(StandardCharsets.US_ASCII), result = new byte[text.length + 3];
        result[0] = 1;
        result[1] = (byte) (text.length >> 8);
        result[2] = (byte) text.length;
        System.arraycopy(text, 0, result, 3, text.length);
        return result;
    }

    static long hash(long h, Object o) { return h * 31 + String.valueOf(o).hashCode(); }

    static long callSites(int n) throws Throwable {
        MethodHandles.Lookup sites = LOOKUP.defineHiddenClass(redirected(), true);
        MethodType type = MethodType.methodType(String.class, int.class);
        MethodHandle all = sites.findStatic(sites.lookupClass(), "all", type);
        MethodHandle mutable = sites.findStatic(sites.lookupClass(), "mutable", type);
        MethodHandle wide = sites.findStatic(sites.lookupClass(), "wide", MethodType.methodType(String.class, long.class, double.class, int.class, Object.class));
        long h = 0;
        log((String) all.invokeExact(5));
        for (int round = 0; round < 6; round++) {
            for (int i = 0; i < n; i++) h = hash(h, (String) all.invokeExact(i));
            for (int i = 0; i < n; i++) h = hash(h, (String) wide.invokeExact((long) i << 33, i * 0.5, i, (Object) "d"));
            for (CallSite site : SITES) if (site.type() == type && !(site instanceof ConstantCallSite)) site.setTarget(target(round % 2 == 0 ? "two" : "one"));
            log("round " + round + " " + (String) all.invokeExact(5) + " " + h);
        }
        SITES.get(0).setTarget(target("throwing"));
        int thrown = 0;
        for (int i = 0; i < n; i++) try { h = hash(h, (String) mutable.invokeExact(i)); } catch (IllegalStateException e) { thrown++; h = hash(h, e.getMessage()); }
        log("thrown " + thrown + " " + h + " bootstraps " + bootstraps);
        for (String name : new String[] { "fails", "isNull", "otherType" }) for (int i = 0; i < 2; i++) {
            try { log((String) sites.findStatic(sites.lookupClass(), name, type).invokeExact(1)); }
            catch (BootstrapMethodError e) { log(name + ": " + e.getClass().getName() + " <- " + (e.getCause() == null ? null : e.getCause().getClass().getName()) + " " + e.getMessage()); }
        }
        return h;
    }

    // The site changes in the loop that runs the code which depends on it.
    static final MutableCallSite COUNTING = new MutableCallSite(MethodType.methodType(int.class, int.class));
    static final MethodHandle COUNTER = COUNTING.dynamicInvoker();
    static int plus(int amount, int x) { return x + amount; }
    static int changing(int x) throws Throwable {
        if (x == 500) set(1000);
        if (x == 1500) set(5);
        return x;
    }
    static void set(int amount) throws ReflectiveOperationException {
        COUNTING.setTarget(MethodHandles.insertArguments(LOOKUP.findStatic(TestC1CallSites.class, "plus", MethodType.methodType(int.class, int.class, int.class)), 0, amount));
    }
    static long inLoop(int n) throws Throwable {
        long sum = 0;
        for (int i = 0; i < n; i++) sum = sum * 3 + (int) COUNTER.invokeExact(changing(i % 2000));
        return sum;
    }

    static final MutableCallSite FLAG = new MutableCallSite(MethodHandles.constant(int.class, 0));
    static final MethodHandle IS_SET = FLAG.dynamicInvoker();
    static String otherThread() throws Throwable {
        for (int round = 1; round <= 5; round++) {
            FLAG.setTarget(MethodHandles.constant(int.class, 0));
            int wanted = round;
            Thread t = new Thread(() -> {
                try { Thread.sleep(10); } catch (InterruptedException e) { throw new AssertionError(e); }
                FLAG.setTarget(MethodHandles.constant(int.class, wanted));
                MutableCallSite.syncAll(new MutableCallSite[] { FLAG });
            });
            t.start();
            int seen;
            while ((seen = (int) IS_SET.invokeExact()) == 0) { }
            t.join();
            if (seen != round) return "saw " + seen + " in " + round;
        }
        return "every change seen";
    }

    interface Shape { int area(int x); default int twice(int x) { return 2 * area(x); } private int hidden(int x) { return x + 9; }
        static MethodHandle hiddenHandle() throws ReflectiveOperationException { return MethodHandles.lookup().findVirtual(Shape.class, "hidden", MethodType.methodType(int.class, int.class)); } }
    interface Named { String name(); default Object self() { return name(); } }
    static abstract class Base implements Shape, Named { int n; Base(int n) { this.n = n; } int size() { return n; } final int fixed(int x) { return n * 7 + x; } public String name() { return "base" + n; } }
    static class Square extends Base { Square(int n) { super(n); } public int area(int x) { return n * n + x; } public String toString() { return "square" + n; } }
    static class Cube extends Square { Cube(int n) { super(n); } public int area(int x) { return n * n * n - x; } public int twice(int x) { return -x; } int size() { return 3 * n; } public String name() { return "cube"; } }
    static class Line extends Base { Line(int n) { super(n); } public int area(int x) { return 0; } public Object self() { return this; } public String toString() { return "line"; } }

    static int apply(MethodHandle h, Shape s, int x) throws Throwable { return (int) h.invokeExact(s, x); }
    static int applyBase(MethodHandle h, Base b, int x) throws Throwable { return (int) h.invokeExact(b, x); }
    static Object describe(MethodHandle h, Object o) throws Throwable { return (Object) h.invokeExact(o); }

    static long selected(int n) throws Throwable {
        MethodType intToInt = MethodType.methodType(int.class, int.class);
        MethodType general = MethodType.genericMethodType(1);
        MethodHandle[] shapes = { LOOKUP.findVirtual(Shape.class, "area", intToInt), LOOKUP.findVirtual(Shape.class, "twice", intToInt), Shape.hiddenHandle() };
        MethodHandle[] bases = {
            LOOKUP.findVirtual(Base.class, "area", intToInt), LOOKUP.findVirtual(Base.class, "twice", intToInt), LOOKUP.findVirtual(Base.class, "fixed", intToInt),
            MethodHandles.dropArguments(LOOKUP.findVirtual(Base.class, "size", MethodType.methodType(int.class)), 1, int.class),
        };
        MethodHandle[] objects = {
            LOOKUP.findVirtual(Object.class, "toString", MethodType.methodType(String.class)).asType(general),
            LOOKUP.findVirtual(Named.class, "toString", MethodType.methodType(String.class)).asType(general),
            LOOKUP.findVirtual(Named.class, "name", MethodType.methodType(String.class)).asType(general),
            LOOKUP.unreflect(Named.class.getDeclaredMethod("self")).asType(general),
            LOOKUP.unreflect(Base.class.getDeclaredMethod("name")).asType(general),
        };
        Base[] all = { new Square(3), new Cube(4), new Line(5), new Cube(6), new Square(7) };
        long h = 0;
        for (int i = 0; i < n; i++) {
            Base b = all[i % all.length];
            h = h * 31 + apply(shapes[i % shapes.length], b, i);
            h = h * 31 + applyBase(bases[i % bases.length], b, i);
            h = hash(h, describe(objects[i % objects.length], b));
        }
        for (Object wrong : new Object[] { null, "text" }) for (MethodHandle o : objects) {
            try { log(String.valueOf(describe(o, wrong))); } catch (NullPointerException | ClassCastException e) { log(e.getClass().getName()); }
        }
        try { apply(shapes[0], null, 1); } catch (NullPointerException e) { log("null shape"); }
        for (MethodHandle m : new MethodHandle[] { shapes[0], shapes[1], bases[1], bases[2], LOOKUP.findVirtual(Shape.class, "toString", MethodType.methodType(String.class)) }) {
            MethodHandleInfo info = LOOKUP.revealDirect(m);
            log(info.getDeclaringClass().getName() + " " + info.getName() + " " + MethodHandleInfo.referenceKindToString(info.getReferenceKind()));
        }
        try { LOOKUP.findStatic(Shape.class, "area", intToInt); } catch (IllegalAccessException e) { log("not static"); }
        try { LOOKUP.findVirtual(TestC1CallSites.class, "one", MethodType.methodType(String.class, int.class)); } catch (IllegalAccessException e) { log("not virtual"); }
        return h;
    }

    // Bootstrap methods of the JDK, with fixed and variable numbers of arguments.
    record Point(int x, long y, String s, double[] d) { }
    static long bootstrapped(int n) {
        long h = 0;
        for (int i = 0; i < n; i++) {
            int k = i;
            Point p = new Point(i, i * 3L, "p" + i % 10, null), q = new Point(i, i * 3L, "p" + i % 10, null);
            IntUnaryOperator plain = x -> x + k, serializable = (IntUnaryOperator & Serializable) x -> x * k;
            h = hash(h, p) + p.hashCode() + (p.equals(q) ? 1 : 0) + plain.applyAsInt(3) + serializable.applyAsInt(4);
            h = switch ((Object) (i % 3 == 0 ? p : i % 3 == 1 ? "text" : (Object) i)) { case Point(int x, long y, String s, double[] d) when x > 5 -> h + x; case String s -> h ^ s.length(); case Integer j -> h - j; default -> h; };
        }
        return h;
    }

    static long digest(int n, byte[] sites) throws Throwable {
        sitesClass = sites;
        set(1);
        long h = callSites(n);
        h = h * 31 + inLoop(20 * n);
        h = h * 31 + selected(10 * n);
        return h * 31 + bootstrapped(n);
    }

    public static void main(String[] args) throws Throwable {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 3000;
        verbose = true;
        try (var in = TestC1CallSites.class.getResourceAsStream("TestC1CallSites$Sites.class")) { sitesClass = in.readAllBytes(); }
        set(1);
        System.out.println("call sites " + callSites(n));
        System.out.println("in a loop " + inLoop(20 * n));
        System.out.println(otherThread());
        System.out.println("selected " + selected(10 * n));
        System.out.println("bootstrapped " + bootstrapped(n));
    }
}
