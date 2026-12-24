import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Array;
import java.util.Arrays;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicReferenceArray;

/** Reference array elements by every route: bytecodes, copies, atomics, reflection, and under collections. */
public class TestReferenceArrays {
    static final StringBuilder out = new StringBuilder();
    static void log(Object s) { out.append(s).append('\n'); }

    static void copies() {
        String[] a = {"a", "b", "c", null, "e", "f", "g"};
        System.arraycopy(a, 0, a, 2, 5); log(Arrays.toString(a));
        System.arraycopy(a, 3, a, 0, 4); log(Arrays.toString(a));
        Object[] o = new Object[9];
        System.arraycopy(a, 1, o, 3, 5); log(Arrays.toString(o));
        Object[] mixed = {"x", "y", 3, "z"};
        String[] s = {"-", "-", "-", "-"};
        try { System.arraycopy(mixed, 0, s, 0, 4); } catch (ArrayStoreException e) { log(e.getMessage()); }
        log(Arrays.toString(s));
        Object[] c = o.clone(); c[0] = "new"; log(o[0] + " " + c[0] + " " + c[4] + " " + c.length);
        log(Arrays.toString(Arrays.copyOf(a, 9)) + Arrays.toString(Arrays.copyOfRange(a, 2, 5, Object[].class)));
        try { Object[] n = new Integer[2]; n[1] = "s"; } catch (ArrayStoreException e) { log(e.getMessage()); }
    }

    static void atomics() {
        AtomicReferenceArray<String> r = new AtomicReferenceArray<>(5);
        for (int i = 0; i < 5; i++) r.set(i, "v" + i);
        String old = r.get(2);
        log(r.compareAndSet(2, old, "w") + " " + r.compareAndSet(2, old, "x") + " " + r.getAndSet(1, null) + " " + r);
        log(r.compareAndExchange(3, r.get(3), "y") + " " + r.compareAndExchange(3, "nope", "z") + " " + r);
        VarHandle vh = MethodHandles.arrayElementVarHandle(Object[].class);
        Object[] a = {1, 2, 3};
        Object two = a[1];
        log(vh.compareAndSet(a, 1, two, "two") + " " + vh.getVolatile(a, 1) + " " + vh.getAndSet(a, 0, "one"));
        vh.setRelease(a, 2, null); log(Arrays.toString(a));
        ConcurrentHashMap<Integer, String> m = new ConcurrentHashMap<>();
        for (int i = 0; i < 500; i++) m.put(i * 7919, "n" + i);
        for (int i = 0; i < 500; i += 3) m.remove(i * 7919);
        long h = 0; for (int i = 0; i < 500; i++) { String v = m.get(i * 7919); h = h * 31 + (v == null ? 1 : v.hashCode()); }
        log(m.size() + " " + h);
    }

    static void shapes() {
        int[][][] d = new int[3][4][5]; d[2][3][4] = 9; d[1] = null; log(Arrays.deepToString(d));
        Object[] self = new Object[3]; self[1] = self; log(((Object[]) self[1])[1] == self);
        Object p = Array.newInstance(String.class, 3); Array.set(p, 2, "r"); log(Array.get(p, 2) + " " + Array.get(p, 0));
        for (int n = 0; n < 20; n++) {
            Object[] a = new Object[n]; Object[] b = new Object[n];
            Arrays.fill(a, "f"); int nulls = 0;
            for (Object x : b) if (x == null) nulls++;
            for (Object x : a) if (x != "f") nulls = -1000;
            if (nulls != n) log("bad " + n);
        }
        Object[] big = new Object[700_000]; big[699_999] = "end"; big[0] = "start";
        int set = 0; for (Object x : big) if (x != null) set++;
        log(set + " " + big[699_999]);
    }

    /** Old arrays pointing at young objects: each store must be found by the next collection. */
    static void collections() {
        Object[][] table = new Object[300][];
        for (int i = 0; i < table.length; i++) table[i] = new Object[101 + i % 7];
        long h = 0;
        for (int i = 0; i < 400_000; i++) {
            Object[] row = table[(i * 31) % table.length];
            int k = (i * 17) % row.length;
            if (row[k] != null) h = h * 31 + ((int[]) row[k])[0];
            row[k] = new int[] {i, i + 1, i + 2};
            if (i % 5 == 0) System.arraycopy(row, 0, row, 1, 20);
        }
        for (Object[] row : table) for (Object x : row) h = h * 31 + (x == null ? 0 : ((int[]) x)[2]);
        log(h);
    }

    public static int test() {
        out.setLength(0);
        copies(); atomics(); shapes(); collections();
        return out.toString().hashCode();
    }
    public static void main(String[] a) { int h = test(); System.out.print(out); System.out.println(h); }
}
