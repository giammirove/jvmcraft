import java.lang.ref.Cleaner;
import java.lang.ref.PhantomReference;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.WeakHashMap;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.BooleanSupplier;

/** What the collector does with references of each strength, and what Java sees of it. */
@SuppressWarnings({"removal", "deprecation"})
public class TestReferences {
    /** Divides the numbers of objects, for modes that collect all the time. */
    static int scale = 1;
    static Object sink;
    static byte[][] garbage = new byte[64][];

    /** Collect until it holds: the ReferenceHandler and the Finalizer are other threads. */
    static boolean gcUntil(BooleanSupplier holds) throws Exception {
        for (int i = 0; i < 400; i++) {
            System.gc();
            if (holds.getAsBoolean()) return true;
            Thread.sleep(5);
        }
        return false;
    }
    /** Collections of the young generation only, as far as the heap has room. */
    static boolean allocateUntil(BooleanSupplier holds) {
        for (int i = 0; i < 4_000_000; i++) {
            garbage[i & 63] = new byte[1024];
            if ((i & 1023) == 0 && holds.getAsBoolean()) return true;
        }
        return false;
    }

    static WeakReference<Object> weakTo(ReferenceQueue<Object> q) { return new WeakReference<>(new Object(), q); }

    static String weak() throws Exception {
        Object strong = new Object();
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        WeakReference<Object> kept = new WeakReference<>(strong, q), gone = weakTo(q);
        boolean cleared = gcUntil(() -> gone.get() == null);
        Reference<?> first = q.remove(5000);
        String r = cleared + " " + (first == gone) + " " + gone.refersTo(null) + " " + (kept.get() == strong) + " " + kept.refersTo(strong)
            + " " + (q.poll() == null) + " " + gone.enqueue();
        Reference.reachabilityFence(strong);
        return r;
    }

    static String weakInYoungCollection() {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        WeakReference<Object> r = weakTo(q);
        return "" + allocateUntil(() -> r.get() == null);
    }

    /** A referent that lives as long as other weak ones are the only way to it. */
    static String weakChain() throws Exception {
        WeakReference<WeakReference<Object>> outer = new WeakReference<>(weakTo(null));
        Object strong = new Object();
        WeakReference<Object> inner = new WeakReference<>(strong);
        WeakReference<WeakReference<Object>> ofInner = new WeakReference<>(inner);
        boolean cleared = gcUntil(() -> outer.get() == null);
        String r = cleared + " " + (ofInner.get() == inner) + " " + (inner.get() == strong);
        Reference.reachabilityFence(inner);
        Reference.reachabilityFence(strong);
        return r;
    }

    static String clearAndEnqueue() throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        Object o = new Object();
        WeakReference<Object> a = new WeakReference<>(o, q), b = new WeakReference<>(o, q);
        a.clear();
        System.gc();
        boolean notQueued = q.remove(20) == null;
        boolean enqueued = b.enqueue(), again = b.enqueue();
        String r = a.get() + " " + notQueued + " " + enqueued + " " + again + " " + b.get() + " " + (q.poll() == b) + " " + q.poll();
        Reference.reachabilityFence(o);
        return r;
    }

    static String queues() throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        List<WeakReference<Object>> refs = new ArrayList<>();
        for (int i = 0; i < 5000; i++) refs.add(new WeakReference<>(new int[i % 50], q));
        AtomicInteger n = new AtomicInteger();
        boolean all = gcUntil(() -> { while (q.poll() != null) n.incrementAndGet(); return n.get() >= 5000; });
        return all + " " + n + " " + refs.stream().allMatch(r -> r.get() == null);
    }

    static String softKept() {
        SoftReference<Object> r = new SoftReference<>(new int[] {42});
        for (int i = 0; i < 5; i++) System.gc();
        return "" + (r.get() instanceof int[] a && a[0] == 42);
    }

    static boolean fillHeap() {
        List<byte[]> all = new ArrayList<>();
        try { while (true) all.add(new byte[1 << 20]); } catch (OutOfMemoryError e) { return true; }
    }
    /** Before the heap is full the soft references go. */
    static String softCleared() {
        List<SoftReference<byte[]>> cache = new ArrayList<>();
        SoftReference<Object> small = new SoftReference<>(new Object());
        long max = Runtime.getRuntime().maxMemory();
        for (long sum = 0; sum < 3 * max; sum += 1 << 20) cache.add(new SoftReference<>(new byte[1 << 20]));
        long cleared = cache.stream().filter(r -> r.get() == null).count();
        boolean isOut = fillHeap();
        boolean noneLeft = cache.stream().allMatch(r -> r.get() == null) && small.get() == null;
        return (cleared > 0) + " " + isOut + " " + noneLeft;
    }

    static PhantomReference<Object> phantomTo(ReferenceQueue<Object> q) { return new PhantomReference<>(new Object(), q); }
    static String phantom() throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        Object strong = new Object();
        PhantomReference<Object> kept = new PhantomReference<>(strong, q), gone = phantomTo(q);
        boolean cleared = gcUntil(() -> gone.refersTo(null));
        Reference<?> first = q.remove(5000);
        String r = cleared + " " + (first == gone) + " " + gone.get() + " " + kept.get() + " " + kept.refersTo(strong) + " " + (q.poll() == null);
        Reference.reachabilityFence(strong);
        return r;
    }

    static final AtomicInteger finalized = new AtomicInteger();
    static class Finalizable {
        int id;
        Finalizable(int id) { this.id = id; }
        @Override protected void finalize() throws Throwable { if (id >= 0) finalized.incrementAndGet(); }
    }
    static class Inherits extends Finalizable { Inherits(int id) { super(id); } }
    static class Empty extends Finalizable { Empty() { super(1); } @Override protected void finalize() {} }
    static class Throws extends Finalizable {
        Throws() { super(1); }
        @Override protected void finalize() throws Throwable { super.finalize(); throw new IllegalStateException("ignored"); }
    }
    static void makeFinalizable() {
        for (int i = 0; i < 100; i++) { sink = new Finalizable(i); sink = new Inherits(i); sink = new Empty(); sink = new Throws(); }
        sink = null;
    }
    static String finalizers() throws Exception {
        finalized.set(0);
        makeFinalizable();
        boolean all = gcUntil(() -> finalized.get() >= 300);
        for (int i = 0; i < 5; i++) { System.gc(); System.runFinalization(); }
        return all + " " + finalized;
    }

    static Resurrected saved;
    static int resurrections;
    static class Resurrected {
        final int[] state = {7};
        @Override protected void finalize() { resurrections++; saved = this; }
    }
    static void makeResurrected(WeakReference<?>[] weak, PhantomReference<?>[] phantom, ReferenceQueue<Object> q) {
        Resurrected r = new Resurrected();
        weak[0] = new WeakReference<>(r);
        weak[1] = new WeakReference<>(r.state);
        phantom[0] = new PhantomReference<>(r, q);
    }
    /** Weak references go before the finalizer runs, phantom ones after it, and it runs once. */
    static String resurrection() throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        WeakReference<?>[] weak = new WeakReference<?>[2];
        PhantomReference<?>[] phantom = new PhantomReference<?>[1];
        makeResurrected(weak, phantom, q);
        boolean ran = gcUntil(() -> saved != null);
        String r = ran + " " + (weak[0].get() == null) + " " + (weak[1].get() == null) + " " + saved.state[0] + " " + phantom[0].refersTo(null) + " " + (q.poll() == null);
        saved = null;
        boolean gone = gcUntil(() -> phantom[0].refersTo(null));
        System.runFinalization();
        return r + " " + gone + " " + (q.remove(5000) == phantom[0]) + " " + resurrections + " " + (saved == null);
    }

    static class Fails extends Finalizable {
        Fails(int id) { super(id); if (id % 2 == 0) throw new IllegalArgumentException(); }
        Fails(String s) { super(Integer.parseInt(s)); }
    }
    static void makeFailing() {
        for (int i = 0; i < 200; i++) {
            try { sink = new Fails(i); } catch (IllegalArgumentException e) { }
            // Object's constructor isn't reached.
            try { sink = new Fails("x" + i); } catch (IllegalArgumentException e) { }
        }
        sink = null;
    }
    static String failingConstructors() throws Exception {
        finalized.set(0);
        makeFailing();
        boolean all = gcUntil(() -> finalized.get() >= 200);
        for (int i = 0; i < 5; i++) { System.gc(); System.runFinalization(); }
        return all + " " + finalized;
    }

    static class Copied extends Finalizable implements Cloneable {
        Copied() { super(1); }
        @Override public Copied clone() throws CloneNotSupportedException { return (Copied) super.clone(); }
    }
    static void makeClones() throws Exception { for (int i = 0; i < 100; i++) sink = new Copied().clone(); sink = null; }
    static String clones() throws Exception {
        finalized.set(0);
        makeClones();
        return gcUntil(() -> finalized.get() >= 200) + " " + finalized;
    }

    /** The constructors get compiled before there is a class with a finalizer. */
    static class Plain { int x; Plain(int x) { this.x = x; } }
    static class Special extends Plain {
        Special(int x) { super(x); }
        @Override protected void finalize() { finalized.incrementAndGet(); }
    }
    static int makePlain(int n) { int sum = 0; for (int i = 0; i < n; i++) sum += new Plain(i).x; return sum; }
    static void makeSpecial(int n) { for (int i = 0; i < n; i++) { Special s = new Special(i); if (s.x == -1) sink = s; } }
    static String compiled() throws Exception {
        finalized.set(0);
        long sum = 0;
        for (int i = 0; i < 200; i++) sum += makePlain(1000 / scale);
        for (int i = 0; i < 200; i++) makeSpecial(100 / scale);
        return sum + " " + gcUntil(() -> finalized.get() >= 20_000 / scale) + " " + finalized;
    }

    static void fill(WeakHashMap<Object, Integer> map) { for (int i = 0; i < 1000; i++) map.put(new Object(), i); }
    static String weakHashMap() throws Exception {
        WeakHashMap<Object, Integer> map = new WeakHashMap<>();
        Object key = new Object();
        map.put(key, -1);
        fill(map);
        boolean one = gcUntil(() -> map.size() == 1);
        return one + " " + map.get(key);
    }

    static Cleaner.Cleanable register(Cleaner c, Runnable action) { return c.register(new Object(), action); }
    static String cleaner() throws Exception {
        Cleaner cleaner = Cleaner.create();
        AtomicInteger byCollector = new AtomicInteger(), explicit = new AtomicInteger();
        register(cleaner, byCollector::incrementAndGet);
        Object o = new Object();
        Cleaner.Cleanable c = cleaner.register(o, explicit::incrementAndGet);
        c.clean();
        c.clean();
        boolean ran = gcUntil(() -> byCollector.get() > 0);
        return ran + " " + byCollector + " " + explicit;
    }

    static WeakReference<String> interned(int i) { return new WeakReference<>(("interned " + i).intern()); }
    static String internedStrings() throws Exception {
        WeakReference<String> r = interned(1);
        WeakReference<String> literal = new WeakReference<>("a literal");
        boolean gone = gcUntil(() -> r.get() == null);
        return gone + " " + (literal.get() == "a literal") + " " + (("a " + (gone ? "literal" : "")).intern() == literal.get());
    }

    static String threads() throws Exception {
        ReferenceQueue<Object> q = new ReferenceQueue<>();
        AtomicInteger bad = new AtomicInteger();
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                List<Reference<Object>> refs = new ArrayList<>();
                List<Object> strong = new ArrayList<>();
                for (int i = 0; i < 20_000 / scale; i++) {
                    Object o = new int[] {i};
                    if (i % 100 == 0) strong.add(o);
                    refs.add(i % 2 == 0 ? new WeakReference<>(o, q) : new PhantomReference<>(o, q));
                    if (i % (5_000 / scale) == 0) System.gc();
                }
                for (int i = 0; i < 20_000 / scale; i += 100) if (refs.get(i).get() != strong.get(i / 100) || ((int[]) strong.get(i / 100))[0] != i) bad.incrementAndGet();
            });
            threads[t].start();
        }
        for (Thread t : threads) t.join();
        return bad + " " + (q.remove(5000) != null);
    }

    interface Case { String run() throws Exception; }
    static void show(String name, Case c) {
        String r;
        try { r = c.run(); } catch (Throwable t) { r = t.toString(); }
        System.out.println(name + ": " + r);
    }
    public static void main(String[] args) {
        String only = args.length > 0 ? args[0] : "";
        if (args.length > 1) scale = Integer.parseInt(args[1]);
        Object[][] cases = {
            {"weak", (Case) TestReferences::weak}, {"weakInYoungCollection", (Case) TestReferences::weakInYoungCollection},
            {"weakChain", (Case) TestReferences::weakChain}, {"clearAndEnqueue", (Case) TestReferences::clearAndEnqueue},
            {"queues", (Case) TestReferences::queues}, {"softKept", (Case) TestReferences::softKept},
            {"phantom", (Case) TestReferences::phantom}, {"finalizers", (Case) TestReferences::finalizers},
            {"resurrection", (Case) TestReferences::resurrection}, {"failingConstructors", (Case) TestReferences::failingConstructors},
            {"clones", (Case) TestReferences::clones}, {"compiled", (Case) TestReferences::compiled},
            {"weakHashMap", (Case) TestReferences::weakHashMap}, {"cleaner", (Case) TestReferences::cleaner},
            {"internedStrings", (Case) TestReferences::internedStrings}, {"threads", (Case) TestReferences::threads},
            {"softCleared", (Case) TestReferences::softCleared},
        };
        for (Object[] c : cases) if (only.isEmpty() || only.equals(c[0])) show((String) c[0], (Case) c[1]);
    }
}
