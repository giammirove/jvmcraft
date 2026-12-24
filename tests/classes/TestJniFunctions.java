import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.util.Arrays;

/**
 * The functions of JNI, called by tests/native/jni_functions.c. The argument of main is that
 * library.
 */
public class TestJniFunctions {
    interface Constants { int CONSTANT = 42; }
    static class Point implements Constants {
        final int x; final long y;
        Point(int x, long y) { this.x = x; this.y = y; }
        public String toString() { return "Point " + x + " " + y; }
    }
    static class Base {
        String join(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o, double e) {
            return "Base " + TestJniFunctions.join(z, b, c, s, i, j, f, d, o, e);
        }
    }
    static class Derived extends Base {
        String join(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o, double e) {
            return "Derived " + TestJniFunctions.join(z, b, c, s, i, j, f, d, o, e);
        }
    }
    static String join(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o, double e) {
        System.gc();
        return z + " " + b + " " + (int) c + " " + s + " " + i + " " + j + " " + f + " " + d + " " + o + " " + e;
    }
    static class Results {
        int calls;
        void v() { calls++; }
        boolean z() { return calls == 1; }
        byte b() { return -1; }
        char c() { return 0xffff; }
        short s() { return -2; }
        int i() { return -3; }
        long j() { return Long.MIN_VALUE; }
        float f() { return 0.5f; }
        double d() { return -0.25; }
        static int si() { return 9; }
        static long sj() { return Long.MAX_VALUE; }
        static float sf() { return 3.5f; }
        static double sd() { return 1e300; }
        static boolean sz() { return true; }
    }
    static class SuperFields { boolean z; byte b = 127; char c = 'a'; Object o = "o"; static Object so = "so"; static int si = 7; }
    static class Fields extends SuperFields {
        short s = -1; volatile int i = Integer.MAX_VALUE; long j = 1L << 40; float f = 1.5f; volatile double d = 2.5;
        static boolean sz; static byte sb = -1; static char sc = 'b'; static short ss = 5; static volatile long sj = 11;
        static float sf = 0.5f; static double sd = -1.5;
        public String toString() {
            return z + " " + b + " " + c + " " + s + " " + i + " " + j + " " + f + " " + d + " " + o + " | "
                + sz + " " + sb + " " + sc + " " + ss + " " + si + " " + sj + " " + sf + " " + sd + " " + so;
        }
    }
    static abstract class Abstract { static native void nothing(); }

    static volatile Thread visitor;
    static native String guest(String name, ThreadGroup group, boolean daemon, Object lock, boolean fail);
    static native int detach();
    /** Called on a thread that native code attaches. */
    static String visit() {
        Thread t = visitor = Thread.currentThread();
        t.setUncaughtExceptionHandler((thread, e) -> visitorFailure = e + " " + (thread == Thread.currentThread()));
        churn();
        // The number of a thread without a name depends on what ran before.
        return t.getName().replaceAll("[0-9]+", "N") + " " + t.getThreadGroup().getName() + " " + t.isDaemon() + " " + t.isAlive() + " " + t.getState()
            + " " + t.getPriority() + " " + (t.getContextClassLoader() == ClassLoader.getSystemClassLoader()) + " " + Thread.getAllStackTraces().containsKey(t)
            + " " + detach();
    }
    static volatile String visitorFailure;
    static String guests(String name, ThreadGroup group, boolean daemon, Object lock, boolean fail) throws Exception {
        visitorFailure = null;
        String s = guest(name, group, daemon, lock, fail);
        Thread t = visitor;
        t.join();
        boolean free = lock == null || java.util.concurrent.CompletableFuture.supplyAsync(() -> { synchronized (lock) { return true; } }).get(20, java.util.concurrent.TimeUnit.SECONDS);
        return s + " | " + t.isAlive() + " " + t.getState() + " " + t.getThreadGroup() + " " + free + " " + visitorFailure;
    }

    static native String arguments(boolean z, byte b, char c, short s, int i, long j, float f, double d, Object o,
        float f2, float f3, float f4, float f5, float f6, float f7, float f8, double d2, int i2, long j2);
    static native boolean returnBoolean(int i);
    static native byte returnByte(int i);
    static native char returnChar(int i);
    static native short returnShort(int i);
    static native float returnFloat(float f);
    static native double returnDouble(double d);
    static native Object[] calls(Base o, Object arg);
    static native String results(Results o);
    static native void fields(Fields o);
    static native int interfaceConstant(Class<?> c);
    static native Object construct(int x, long y);
    static native Object allocate(Class<?> c);
    static native void lookUp(int kind, Class<?> c, String name, String signature);
    static native Class<?> findClass(String name);
    static native String classes(Class<?> a, Class<?> b, Object o);
    static native Class<?> superclass(Class<?> c);
    static native Object module(Class<?> c);
    static native Class<?> define(String name, ClassLoader loader, byte[] bytes);
    static native String exceptions(Runnable thrower);
    static native void rethrow(Throwable t);
    static native int throwNew(Class<?> c, String message);
    static native String strings(String s);
    static native String copyString(String s, boolean utf);
    static native String stringRegion(String s, int start, int len, boolean utf);
    static native byte[] Bytes(byte[] a, int mode);
    static native char[] Chars(char[] a, int mode);
    static native short[] Shorts(short[] a, int mode);
    static native int[] Ints(int[] a, int mode);
    static native long[] Longs(long[] a, int mode);
    static native float[] Floats(float[] a, int mode);
    static native double[] Doubles(double[] a, int mode);
    static native boolean[] Booleans(boolean[] a, int mode);
    static native void critical(int[] a);
    static native void arrayRegion(int[] a, int start, int len);
    static native void newArray(int len);
    static native Object[] objectArray(int len, Class<?> c, Object o);
    static native Object elementAt(Object[] a, int i);
    static native void setElementAt(Object[] a, int i, Object o);
    static native String references(Object o);
    static native void keep(Object strong, Object weak);
    static native Object kept(boolean strong);
    static native void forget();
    static native int moving(Object[] objects, Runnable churn);
    static native int enter(Object o);
    static native int leave(Object o);
    static native Object method(Class<?> c, Object m, boolean isStatic);
    static native Object field(Class<?> c, Object f, boolean isStatic);
    static native ByteBuffer buffer(int capacity);
    static native String inspect(Object b);
    static native int registerNatives(String name);
    static native int registered(int i);
    static int notNative(int i) { return i; }
    static native String versions();

    static final StringBuilder output = new StringBuilder();
    interface Action { Object run() throws Throwable; }

    static void show(String what, Action a) {
        String result;
        try {
            Object r = a.run();
            result = r instanceof Object[] o ? Arrays.deepToString(o) : String.valueOf(r);
        } catch (Throwable t) {
            result = t + (t.getCause() == null ? "" : " / " + t.getCause());
        }
        output.append(what).append(": ").append(result).append('\n');
    }

    static Object sink;
    static void churn() {
        for (int i = 0; i < 200_000; i++) sink = new byte[i % 100];
        System.gc();
    }

    static Object threads() throws Exception {
        Object lock = new Object();
        int[] count = {0};
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 2000; i++) {
                    if (i % 2 == 0) { enter(lock); count[0]++; leave(lock); }
                    else synchronized (lock) { enter(lock); count[0]++; leave(lock); }
                }
            });
            threads[t].start();
        }
        for (Thread t : threads) t.join();
        return count[0];
    }

    /** A native method that blocks doesn't keep others from collecting. */
    static Object blockedInNative() throws Exception {
        Object lock = new Object();
        Thread t;
        synchronized (lock) {
            t = new Thread(() -> { enter(lock); leave(lock); });
            t.start();
            while (t.getState() != Thread.State.BLOCKED) Thread.onSpinWait();
            churn();
        }
        t.join();
        return "done";
    }

    public static void main(String[] args) throws Throwable { System.out.print(run(args[0])); }

    static String run(String library) throws Throwable {
        System.load(library);
        show("arguments", () -> arguments(true, (byte) -5, 'x', (short) -500, 1 << 30, -1L, 1.25f, 2.5, "o", 2, 3, 4, 5, 6, 7, 8, 9, 10, 11));
        show("small results", () -> returnBoolean(1) + " " + returnBoolean(0) + " " + returnByte(0x1ff) + " " + (int) returnChar(-1)
            + " " + returnShort(0x18000) + " " + returnFloat(1.25f) + " " + returnDouble(-3.5));
        show("calls", () -> calls(new Derived(), "arg"));
        show("results", () -> results(new Results()));
        Fields fields = new Fields();
        show("fields", () -> { fields(fields); return fields; });
        show("interface constant", () -> interfaceConstant(Point.class));
        show("construct", () -> construct(-1, 1L << 50));
        show("allocate", () -> allocate(Point.class));
        for (Class<?> c : new Class<?>[] {Abstract.class, Constants.class, int[].class, Class.class}) show("allocate " + c, () -> allocate(c));
        show("no method", () -> { lookUp(0, Point.class, "none", "()V"); return null; });
        show("static as instance", () -> { lookUp(0, Results.class, "si", "()I"); return null; });
        show("instance as static", () -> { lookUp(1, Results.class, "i", "()I"); return null; });
        show("inherited constructor", () -> { lookUp(0, Fields.class, "<init>", "(I)V"); return null; });
        show("inherited method", () -> { lookUp(0, Fields.class, "hashCode", "()I"); return "found"; });
        show("no field", () -> { lookUp(2, Point.class, "x", "J"); return null; });
        show("no static field", () -> { lookUp(3, Point.class, "x", "I"); return null; });
        for (String name : new String[] {"java/lang/String", "[I", "[Ljava/lang/String;", "TestJniFunctions$Base", "java.lang.String", "no/Such"})
            show("find " + name, () -> findClass(name));
        show("classes", () -> classes(Object.class, String.class, "s") + ", " + classes(int.class, int.class, "s") + ", "
            + classes(Object[].class, String[].class, new String[0]) + ", " + classes(int.class, long.class, 1));
        show("superclass", () -> superclass(Derived.class) + " " + superclass(Object.class) + " " + superclass(Runnable.class) + " "
            + superclass(int.class) + " " + superclass(int[].class));
        show("module", () -> module(String.class));
        show("exceptions", () -> exceptions(() -> { throw new IllegalStateException("from Java"); }));
        show("throw", () -> { rethrow(new java.io.IOException("same")); return null; });
        show("throwNew", () -> throwNew(IllegalArgumentException.class, "message é"));
        show("throwNew null", () -> throwNew(IllegalArgumentException.class, null));
        for (String s : new String[] {"", "ascii", "é\0ÿ", "€uro 😀", "\ud800"}) {
            show("string", () -> strings(s));
            show("copies", () -> copyString(s, true).equals(s) + " " + copyString(s, false).equals(s) + " " + (copyString(s, true) == s));
        }
        show("regions", () -> stringRegion("héllo", 1, 3, true) + " " + stringRegion("h€llo", 1, 3, false) + " " + stringRegion("hello", 5, 0, true));
        show("bad region", () -> stringRegion("hello", 3, 3, false));
        for (int mode = 0; mode <= 2; mode++) {
            int m = mode;
            show("arrays " + m, () -> {
                byte[] b = {1, -128}; char[] c = {'a', 0xffff}; short[] s = {-1, 5}; int[] i = {1, 2}; long[] j = {1L << 40};
                float[] f = {1.5f}; double[] d = {2.5, 3}; boolean[] z = {false, false};
                return new Object[] {Bytes(b, m), b, Chars(c, m).length, (int) c[0], Shorts(s, m), s, Ints(i, m), i, Longs(j, m), j,
                    Floats(f, m), f, Doubles(d, m), d, Booleans(z, m), z, Ints(new int[0], m)};
            });
        }
        show("critical", () -> { int[] a = {1, 2}; critical(a); return Arrays.toString(a); });
        show("array region", () -> { arrayRegion(new int[5], 3, 3); return null; });
        show("negative region", () -> { arrayRegion(new int[5], -1, 3); return null; });
        show("negative array", () -> { newArray(-1); return null; });
        show("object arrays", () -> new Object[] {objectArray(3, String.class, "e"), objectArray(2, int[].class, null).getClass(), objectArray(0, String[].class, null).getClass()});
        show("element", () -> elementAt(new String[] {"a", "b"}, 1));
        show("bad element", () -> elementAt(new String[2], 2));
        show("bad store", () -> { setElementAt(new String[2], 1, 5); return null; });
        show("bad store 2", () -> { setElementAt(new int[2][], 0, "s"); return null; });
        show("references", () -> references("o"));
        show("moving", () -> { Object[] o = new Object[100]; for (int i = 0; i < 100; i++) o[i] = new Point(i, i); return moving(o, TestJniFunctions::churn); });
        show("global", () -> {
            keep(new Point(1, 2), new Point(3, 4));
            churn();
            String r = kept(true) + " " + kept(false);
            forget();
            return r;
        });
        show("monitors", TestJniFunctions::threads);
        show("blocked", TestJniFunctions::blockedInNative);
        show("not locked", () -> leave(new Object()));
        show("null monitor", () -> enter(null));
        for (Method m : new Method[] {Results.class.getDeclaredMethod("si"), Results.class.getDeclaredMethod("i")})
            show("method", () -> method(Results.class, m, m.getName().startsWith("s")).equals(m));
        var constructor = Point.class.getDeclaredConstructor(int.class, long.class);
        show("constructor", () -> method(Point.class, constructor, false).equals(constructor));
        for (Field f : new Field[] {Fields.class.getDeclaredField("sj"), Fields.class.getDeclaredField("d")})
            show("field", () -> field(Fields.class, f, f.getName().equals("sj")).equals(f));
        show("buffer", () -> { ByteBuffer b = buffer(10); return b + " " + b.get(4) + " " + inspect(b) + " " + inspect(ByteBuffer.allocate(4)); });
        show("not registered", () -> registered(1));
        show("register", () -> registerNatives("registered") + " " + registered(1));
        show("register none", () -> registerNatives("none"));
        show("register not native", () -> registerNatives("notNative"));
        show("versions", () -> versions());
        show("guest", () -> guests("guést", null, false, null, false));
        show("guest without a name", () -> guests(null, null, false, null, false));
        show("guest in a group", () -> guests("grouped", new ThreadGroup("group of guests"), false, null, false));
        show("daemon", () -> guests("daemon", null, true, null, false));
        show("guest with a lock", () -> guests("locking", null, false, new Object(), false));
        show("guest that fails", () -> guests("failing", null, false, null, true));
        show("detach", () -> detach());
        return output.toString();
    }
}
