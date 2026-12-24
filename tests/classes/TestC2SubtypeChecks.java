import java.util.function.Predicate;

/** Whether objects are instances: of classes of each depth, also those too deep for the table of a class, of interfaces, and arrays. */
public class TestC2SubtypeChecks {
    interface I { }
    interface J extends I { }
    static class A { int n = 1; }
    static class B extends A { }
    static class C extends B implements I { }
    static class D extends C { }
    static class E extends D { }
    static class F extends E { }
    static class G extends F { }
    static class H extends G { }
    static class K extends H implements J { }
    static class L extends K { }
    static class Other extends A implements J { }

    static boolean isA(Object o) { return o instanceof A; }
    static boolean isB(Object o) { return o instanceof B; }
    static boolean isF(Object o) { return o instanceof F; }
    static boolean isG(Object o) { return o instanceof G; }
    static boolean isH(Object o) { return o instanceof H; }
    static boolean isK(Object o) { return o instanceof K; }
    static boolean isI(Object o) { return o instanceof I; }
    static boolean isJ(Object o) { return o instanceof J; }
    static boolean isNumber(Object o) { return o instanceof Number; }
    static boolean isArray(Object o) { return o instanceof Object[]; }
    static boolean isAs(Object o) { return o instanceof A[]; }
    static boolean isCloneable(Object o) { return o instanceof Cloneable; }
    static int cast(Object o) { try { return ((B) o).n; } catch (ClassCastException e) { return -1; } }
    static int casts(Object[] all) { int s = 0; for (Object o : all) { if (o instanceof A) s += ((A) o).n; if (!(o instanceof G)) s += 100; } return s; }
    static int store(Object[] to, Object o) { try { to[0] = o; return 1; } catch (ArrayStoreException e) { return 0; } }

    static String round() {
        Object[] all = {new A(), new B(), new C(), new D(), new E(), new F(), new G(), new H(), new K(), new L(), new Other(), null, "s", 1, 2.5, new Object(),
            new int[1], new Object[1], new A[1], new B[1], new L[1], new I[1], new A[1][1], new TestC2SubtypeChecks()};
        StringBuilder s = new StringBuilder();
        for (Object o : all) {
            boolean[] is = {isA(o), isB(o), isF(o), isG(o), isH(o), isK(o), isI(o), isJ(o), isNumber(o), isArray(o), isAs(o), isCloneable(o)};
            for (boolean b : is) s.append(b ? '1' : '0');
            s.append(o == null ? 0 : cast(o)).append(store(new B[1], o)).append(store(new I[1], o)).append(store(new Object[1], o)).append(' ');
        }
        return s.append(casts(all)).toString();
    }

    public static void main(String[] args) {
        String first = round();
        System.out.println(first);
        for (int i = 0; i < 20000; i++) if (!round().equals(first)) { System.out.println("round " + i + ": " + round()); return; }
        System.out.println("the same each time");
    }
}
