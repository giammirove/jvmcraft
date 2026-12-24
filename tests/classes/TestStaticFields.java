/** getstatic/putstatic resolution: the declaring class, its initialization, and the shared entry. */
public class TestStaticFields {
    static final StringBuilder out = new StringBuilder();
    static void log(String s) { out.append(s).append('\n'); }

    static class Base { static int x = 1; static long w = 2; static Object o = "base"; static { log("Base init"); } }
    static class Sub extends Base { static int own = 5; static { log("Sub init"); } }
    interface K { int[] ARR = mk(); static int[] mk() { log("K init"); return new int[] {7}; } }
    static class Impl implements K { static { log("Impl init"); } }
    static class Thrower { static int v; static { if (out != null) throw new IllegalStateException("clinit"); } }
    static class Slow {
        static volatile int ready; static int late;
        static { for (int i = 0; i < 3; i++) { ready = ready + 1; late = ready * 10; } log("Slow init " + ready + " " + late); }
    }
    static volatile long vl; static volatile Object vo; static double d; static byte b; static boolean z; static char c; static float f;

    static void inherited() {
        Sub.x = 10; Sub.w = 20L; Sub.o = new int[] {3};
        log(Base.x + " " + Base.w + " " + ((int[]) Base.o)[0] + " " + Sub.x);
        Base.x++; log(Sub.x + " " + Base.x);
    }

    public static int test() {
        out.setLength(0);
        inherited(); inherited();
        log("own"); log("" + Sub.own); Sub.own = 6; log("" + Sub.own);
        log("" + Impl.ARR[0]);
        for (int i = 0; i < 2; i++) try { Thrower.v = i; log("no"); } catch (Throwable t) { log(t.getClass().getName()); }
        Slow.late++; log(Slow.ready + " " + Slow.late);
        for (int i = 0; i < 3000; i++) { vl += i; vo = new int[] {i}; d += 0.5; b++; z = !z; c++; f += 0.25f; }
        log(vl + " " + ((int[]) vo)[0] + " " + d + " " + b + " " + z + " " + (int) c + " " + f);
        return out.toString().hashCode();
    }

    public static void main(String[] a) { int h = test(); System.out.print(out); System.out.println(h); }
}
