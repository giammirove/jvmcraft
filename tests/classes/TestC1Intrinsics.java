import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicIntegerArray;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.atomic.AtomicReferenceArray;

/**
 * Methods that C1 has instructions for: System.arraycopy, those of Unsafe (by the classes
 * that use them), Object.getClass, Class.isInstance, Thread.currentThread, the clocks,
 * Math.fma, and chars in arrays of bytes. Prints the same with every JVM.
 */
public class TestC1Intrinsics {
    interface Shape { int sides(); }
    record Square(int size) implements Shape { public int sides() { return 4; } }
    record Triangle(int size) implements Shape { public int sides() { return 3; } }

    static int copies(int[] from, int[] to, int i) {
        System.arraycopy(from, i & 7, to, i & 3, 8);
        System.arraycopy(to, 0, to, 3, 9);
        System.arraycopy(to, 5, to, 1, 9);
        int sum = 0;
        for (int x : to) sum = sum * 31 + x;
        return sum;
    }

    /** With any arrays, and what it throws. */
    static String copy(Object from, int fromPos, Object to, int toPos, int length) {
        int before = fromPos * 7 + length;
        try {
            System.arraycopy(from, fromPos, to, toPos, length);
            return "ok " + before;
        } catch (RuntimeException e) {
            return e.getClass().getSimpleName() + before;
        }
    }

    static long allCopies(int i) {
        Object[] mixed = {"a", "b", i, "c", null};
        String[] strings = {"x", "y", "z", null, "v"};
        Object[] objects = new Object[5];
        String[] target = {"0", "1", "2", "3", "4"};
        long h = 0;
        h = h * 31 + copy(strings, 1, objects, 0, 3).hashCode();
        h = h * 31 + copy(mixed, 0, target, 1, 4).hashCode();
        h = h * 31 + copy(mixed, 3, target, 0, 2).hashCode();
        h = h * 31 + copy(strings, 0, strings, 1, 4).hashCode();
        h = h * 31 + copy(new byte[] {1, 2, 3}, 0, new boolean[3], 0, i % 3).hashCode();
        h = h * 31 + copy(new int[4], 0, new long[4], 0, 2).hashCode();
        h = h * 31 + copy(new int[4], 0, objects, 0, 0).hashCode();
        h = h * 31 + copy(new int[4], i % 9 - 2, new int[4], 1, i % 5).hashCode();
        h = h * 31 + copy(new char[4], 1, new char[6], i % 7, 3).hashCode();
        h = h * 31 + copy(i % 5 == 0 ? null : strings, 0, i % 7 == 0 ? null : objects, 0, 1).hashCode();
        h = h * 31 + copy("text", 0, objects, 0, 0).hashCode();
        h = h * 31 + copy(new int[2][3], 0, objects, 0, 2).hashCode();
        h = h * 31 + copy(new Integer[] {i, i + 1}, 0, new Number[4], 2, 2).hashCode();
        h = h * 31 + copy(new int[4], Integer.MAX_VALUE, new int[4], 1, Integer.MAX_VALUE).hashCode();
        for (Object o : target) h = h * 31 + (o == null ? 7 : o.hashCode());
        for (Object o : strings) h = h * 31 + (o == null ? 7 : o.hashCode());
        return h;
    }

    static volatile int volatileInt;
    static long volatileLong;
    static Object volatileReference = "";
    int field;
    boolean flag;
    double number;
    static final VarHandle FIELD, FLAG, NUMBER, INTS, STATIC_LONG, STATIC_REFERENCE, BYTES;
    static {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();
            FIELD = lookup.findVarHandle(TestC1Intrinsics.class, "field", int.class);
            FLAG = lookup.findVarHandle(TestC1Intrinsics.class, "flag", boolean.class);
            NUMBER = lookup.findVarHandle(TestC1Intrinsics.class, "number", double.class);
            STATIC_LONG = lookup.findStaticVarHandle(TestC1Intrinsics.class, "volatileLong", long.class);
            STATIC_REFERENCE = lookup.findStaticVarHandle(TestC1Intrinsics.class, "volatileReference", Object.class);
            INTS = MethodHandles.arrayElementVarHandle(int[].class);
            BYTES = MethodHandles.byteArrayViewVarHandle(long[].class, java.nio.ByteOrder.BIG_ENDIAN);
        } catch (ReflectiveOperationException e) { throw new ExceptionInInitializerError(e); }
    }

    static final AtomicInteger INT = new AtomicInteger();
    static final AtomicLong LONG = new AtomicLong();
    static final AtomicReference<Object> REFERENCE = new AtomicReference<>("");
    static final AtomicIntegerArray INT_ARRAY = new AtomicIntegerArray(8);
    static final AtomicReferenceArray<Object> ARRAY = new AtomicReferenceArray<>(8);

    static long atomics(int i) {
        long h = INT.getAndAdd(i) + INT.incrementAndGet() + (INT.compareAndSet(i, 5) ? 1 : 2) + INT.getAndSet(i * 3);
        h = h * 31 + (INT.compareAndSet(i * 3, i) ? 1 : 2) + INT.get();
        h = h * 31 + LONG.getAndAdd(i * 0x1_0000_0001L) + LONG.decrementAndGet() + (LONG.compareAndSet(i, 5) ? 1 : 2);
        h = h * 31 + LONG.getAndSet(-i) + (LONG.compareAndSet(-i, i) ? 1 : 2);
        Object old = REFERENCE.get(), text = "text" + (i & 15);
        h = h * 31 + (REFERENCE.compareAndSet(old, text) ? 1 : 2) + (REFERENCE.compareAndSet(old, "") ? 1 : 2);
        h = h * 31 + REFERENCE.getAndSet(i % 3 == 0 ? null : "other" + (i & 7)).hashCode() + String.valueOf(REFERENCE.get()).hashCode();
        h = h * 31 + INT_ARRAY.getAndAdd(i & 7, i) + INT_ARRAY.incrementAndGet(3) + INT_ARRAY.getAndSet(5, i);
        ARRAY.set(i & 7, text);
        ARRAY.lazySet(i + 1 & 7, i);
        h = h * 31 + ARRAY.getAndSet(i + 1 & 7, "last").hashCode() + (ARRAY.compareAndSet(i & 7, text, null) ? 1 : 2);
        return h * 31 + String.valueOf(ARRAY.get(i & 7)).hashCode();
    }

    long handles(int[] ints, byte[] bytes, int i) {
        FIELD.setVolatile(this, i);
        FLAG.setVolatile(this, (i & 2) != 0);
        NUMBER.setVolatile(this, i * 0.5);
        long h = (int) FIELD.getVolatile(this) + ((boolean) FLAG.getVolatile(this) ? 3 : 4) + (long) ((double) NUMBER.getVolatile(this) * 2);
        h = h * 31 + (int) INTS.getAndAdd(ints, i & 7, i) + (INTS.compareAndSet(ints, 3, i, 9) ? 1 : 2);
        STATIC_LONG.setVolatile((long) i << 20);
        h = h * 31 + (long) STATIC_LONG.getVolatile() + (long) STATIC_LONG.getAndAdd((long) i) + volatileLong;
        STATIC_REFERENCE.setVolatile((Object) ("static" + (i & 3)));
        h = h * 31 + STATIC_REFERENCE.getVolatile().hashCode() + (STATIC_REFERENCE.compareAndSet((Object) "", (Object) "x") ? 1 : 2);
        BYTES.set(bytes, i & 7, h);
        VarHandle.fullFence();
        VarHandle.acquireFence();
        VarHandle.releaseFence();
        return (long) BYTES.get(bytes, i & 7) * 31 + bytes[9] + ints[i & 7] + field;
    }

    static int classes(Object o, Object p, Class<?> c) {
        int h = o.getClass() == p.getClass() ? 1 : 2;
        h = h * 31 + o.getClass().getSimpleName().length();
        h = h * 31 + (Shape.class.isInstance(o) ? 1 : 2) + (Square.class.isInstance(p) ? 1 : 2) + (String[].class.isInstance(p) ? 5 : 6);
        h = h * 31 + (c.isInstance(o) ? 1 : 2) + (int.class.isInstance(o) ? 1 : 2);
        return h * 31 + (o.getClass() == Square.class ? 1 : 2);
    }
    static int classOf(Object o) {
        try { return o.getClass().getSimpleName().length(); } catch (NullPointerException e) { return -1; }
    }

    static int others(int i) {
        long start = System.nanoTime(), millis = System.currentTimeMillis();
        boolean ascends = System.nanoTime() >= start && System.currentTimeMillis() >= millis && millis > 1_600_000_000_000L;
        double d = Math.fma(i * 0.1, 3.7, -1e-3 * i);
        float f = Math.fma(i * 0.1f, 3.7f, -1e-3f * i);
        return (ascends ? 1 : 2) + (Thread.currentThread() == Thread.currentThread() ? 5 : 6) + Thread.currentThread().getName().length() * 0
            + Double.hashCode(d) + Float.hashCode(f);
    }

    /** Strings with chars that don't fit in a byte. */
    static int strings(int i) {
        String s = "\u03b1\u03b2" + (char) (0x400 + i % 200) + i + "\u20ac";
        StringBuilder b = new StringBuilder(s).append('\u4e00').append(s, 1, 3).reverse();
        b.setCharAt(1, (char) (i * 7));
        return s.hashCode() * 31 + b.toString().hashCode() + s.indexOf('\u20ac') * 7 + s.charAt(2) + s.compareTo(b.toString())
            + (s.substring(1).equals(b.toString()) ? 1 : 2) + b.indexOf("\u03b2");
    }

    static final TestC1Intrinsics THIS = new TestC1Intrinsics();
    static final Object[] OBJECTS = {new Square(1), new Triangle(2), "text", 1, new int[2], new String[2], new Square[1][1], TestC1Intrinsics.class};

    static long digest(int n) {
        INT.set(0); LONG.set(0); REFERENCE.set("");
        for (int i = 0; i < 8; i++) { INT_ARRAY.set(i, 0); ARRAY.set(i, null); }
        int[] from = new int[20], ints = new int[8];
        byte[] bytes = new byte[16];
        for (int i = 0; i < from.length; i++) from[i] = i * i;
        ConcurrentHashMap<Integer, Integer> map = new ConcurrentHashMap<>();
        long h = 0;
        for (int i = 0; i < n; i++) {
            h = h * 31 + copies(from, new int[20], i);
            h = h * 31 + allCopies(i);
            h = h * 31 + atomics(i);
            h = h * 31 + THIS.handles(ints, bytes, i);
            Object o = OBJECTS[i % OBJECTS.length], p = OBJECTS[i * 3 % 7];
            h = h * 31 + classes(o, p, i % 2 == 0 ? Shape.class : Object.class) + classOf(i % 50 == 0 ? null : p);
            h = h * 31 + others(i) + strings(i);
            map.merge(i % 100, i, Integer::sum);
            volatileInt = i;
            h += volatileInt;
        }
        for (int v : map.values()) h = h * 31 + v;
        return h;
    }

    /** Several threads at the same counters. */
    static String contended(int n) throws InterruptedException {
        AtomicInteger ints = new AtomicInteger();
        AtomicLong longs = new AtomicLong();
        AtomicReference<Integer> references = new AtomicReference<>(0);
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                for (int i = 0; i < n; i++) {
                    ints.incrementAndGet();
                    longs.getAndAdd(3);
                    references.updateAndGet(x -> x + 1);
                }
            });
            threads[t].start();
        }
        for (Thread t : threads) t.join();
        return ints + " " + longs + " " + references;
    }

    static class D1 {} static class D2 extends D1 {} static class D3 extends D2 {} static class D4 extends D3 {}
    static class D5 extends D4 {} static class D6 extends D5 {} static class D7 extends D6 {} static class D8 extends D7 {}
    /** More superclasses than a class lists by depth. */
    static class D9 extends D8 implements Comparable<D9> { public int compareTo(D9 o) { return 0; } }

    /** isInstance of every class with every object: the class isn't a constant. */
    static int instances(int n) {
        Class<?>[] classes = { Object.class, D1.class, D7.class, D8.class, D9.class, Comparable.class, Cloneable.class, java.util.List.class, String.class,
            Object[].class, String[].class, Comparable[].class, int[].class, Object[][].class, int.class, void.class, Class.class };
        Object[] objects = { null, new Object(), new D1(), new D6(), new D8(), new D9(), "text", 7, new Object[0], new String[0], new D9[0], new int[0],
            new String[0][0], new int[0][0], int.class, new java.util.ArrayList<>() };
        int h = 0;
        for (int i = 0; i < n; i++) h = h * 31 + (instance(classes[i % classes.length], objects[i / classes.length % objects.length]) ? 1 : 2);
        try { h += instance(n > 0 ? null : String.class, "text") ? 1 : 2; } catch (NullPointerException e) { h += 100; }
        return h;
    }
    static boolean instance(Class<?> c, Object o) { return c.isInstance(o); }

    public static void main(String[] args) throws Exception {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 3000;
        for (int m : new int[] {17, 100, n / 3, n}) System.out.println(digest(m));
        System.out.println(contended(n));
        for (int i = 0; i < 3; i++) System.out.println(instances(5000 + i));
    }
}
