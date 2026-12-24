import java.util.function.Supplier;

/** Throwable backtraces: which frames they hold, their order, lines and files,
 *  and which handler an exception reaches. test() returns a digest. */
public class TestStackTraces {
    static final StringBuilder out = new StringBuilder();
    static class Base extends RuntimeException { Base(String m) { super(m); } }
    static class Derived extends Base { Derived() { super("derived"); } }
    static class Own extends RuntimeException { Own() { fillInStackTrace(); } }
    static class Quiet extends RuntimeException { Quiet() { super("quiet", null, false, false); } }
    static class InInit { final Throwable t; InInit() { t = new Throwable("in init"); } }

    static void show(String what, Throwable t) {
        StackTraceElement[] st = t.getStackTrace();
        out.append(what).append(": ").append(t.getClass().getName()).append(' ').append(st.length).append('\n');
        for (int i = 0; i < st.length && i < 6; i++) {
            StackTraceElement e = st[i];
            // main() and test() have different callers; the frames up to them are the same.
            if (e.getMethodName().equals("run")) break;
            out.append("  ").append(e.getModuleName()).append(' ').append(e.getClassName()).append('.').append(e.getMethodName())
               .append(' ').append(e.getFileName()).append(':').append(e.getLineNumber()).append(e.isNativeMethod() ? " native" : "").append('\n');
        }
    }
    static Throwable deep(int n) { return n == 0 ? new Throwable("deep") : deep(n - 1); }
    static void rethrow(Throwable t) throws Throwable { throw t; }
    static int div(int a, int b) { return a / b; }
    static String handlers(RuntimeException e) {
        try {
            try { throw e; }
            catch (IllegalStateException x) { return "ISE"; }
            catch (Base x) { return "Base"; }
            finally { out.append("finally "); }
        } catch (IllegalArgumentException x) { return "IAE"; }
        catch (Exception x) { return "Exception"; }
    }
    /** Several calls and throws per method, at call sites that are already hot. */
    static int leaf(int k) {
        int[] a = new int[1];
        if (k == 0) throw new IllegalStateException("k0");
        if (k == 1) return a[k];
        if (k == 2) return div(k, 0);
        Object o = k == 3 ? null : "s";
        return k == 3
            ? o.hashCode()
            : ((Integer) o).intValue();
    }
    static int mid(int k) {
        int r = leafOk(k);
        r += leafOk(r);
        return r
            + leaf(k)
            + leafOk(k);
    }
    static int leafOk(int k) { return k & 1; }
    static void hot() {
        String first = null;
        for (int n = 0; n < 200; n++) {
            StringBuilder b = new StringBuilder();
            for (int k = 0; k < 5; k++) {
                try { mid(k); } catch (RuntimeException e) {
                    b.append(e.getClass().getSimpleName());
                    for (StackTraceElement x : e.getStackTrace()) {
                        if (x.getMethodName().equals("hot")) break;
                        b.append(' ').append(x.getMethodName()).append(':').append(x.getLineNumber());
                    }
                    b.append('\n');
                }
            }
            if (!b.toString().equals(first)) { out.append("hot ").append(n).append('\n').append(b); first = b.toString(); }
        }
    }
    static synchronized void locked() { throw new IllegalStateException("locked"); }

    static void run() {
        show("plain", new Throwable("plain"));
        show("derived", new Derived());
        show("own", new Own());
        show("quiet", new Quiet());
        show("init", new InInit().t);
        Supplier<Throwable> s = () -> new IllegalStateException("lambda");
        show("lambda", s.get());
        for (int n : new int[] {30, 31, 32, 33, 64, 100}) {
            StackTraceElement[] st = deep(n).getStackTrace();
            int c = 0;
            for (StackTraceElement e : st) if (e.getMethodName().equals("deep")) c++;
            out.append("deep ").append(n).append(" frames ").append(c).append(" last ").append(st[c - 1].getLineNumber()).append('\n');
        }
        out.append("max ").append(deep(1500).getStackTrace().length).append('\n');
        try { div(1, 0); } catch (ArithmeticException e) { show("div", e); }
        try { Object o = null; o.hashCode(); } catch (NullPointerException e) { show("npe", e); }
        try { int[] a = new int[2]; a[2] = 1; } catch (ArrayIndexOutOfBoundsException e) { show("aioobe", e); }
        try { Object o = "x"; Integer i = (Integer) o; } catch (ClassCastException e) { show("cce", e); }
        try { Integer.parseInt("zz"); } catch (NumberFormatException e) { show("parse", e); }
        try { System.arraycopy(new int[1], 0, new int[1], 0, 2); } catch (IndexOutOfBoundsException e) { show("arraycopy", e); }
        try { Class.forName("no.such.Thing"); } catch (ClassNotFoundException e) {
            // Without the loadClass frames: how the VM asks a class loader is not the point here.
            for (StackTraceElement x : e.getStackTrace()) if (x.getMethodName().startsWith("forName")) out.append("  cnfe ").append(x.getMethodName()).append(' ').append(x.getLineNumber()).append('\n');
        }
        try { java.util.List.of(1).add(2); } catch (UnsupportedOperationException e) { show("uoe", e); }
        for (int i : new int[] {-1, Integer.MIN_VALUE, 2}) {
            try { int[] x = new int[2]; out.append(x[i]); } catch (ArrayIndexOutOfBoundsException e) { out.append(e.getMessage()).append('\n'); }
            try { String[] x = new String[2]; x[i] = ""; } catch (ArrayIndexOutOfBoundsException e) { out.append(e.getMessage()).append('\n'); }
            try { long[] x = new long[2]; x[i] = 1; } catch (ArrayIndexOutOfBoundsException e) { out.append(e.getMessage()).append('\n'); }
        }
        Throwable t = new Throwable("kept");
        try { rethrow(t); } catch (Throwable x) { show("rethrown", x); }
        t.fillInStackTrace();
        show("refilled", t);
        t.setStackTrace(new StackTraceElement[] {new StackTraceElement("a.B", "c", "D.java", 7)});
        show("set", t);
        out.append(handlers(new IllegalStateException())).append(' ').append(handlers(new Derived())).append(' ')
           .append(handlers(new IllegalArgumentException())).append(' ').append(handlers(new ArithmeticException())).append('\n');
        try { locked(); } catch (IllegalStateException e) { out.append("holds ").append(Thread.holdsLock(TestStackTraces.class)).append('\n'); }
    }
    public static int test() { out.setLength(0); run(); hot(); return out.toString().hashCode(); }
    public static void main(String[] a) { run(); hot(); System.out.print(out); System.out.println(test()); }
}
