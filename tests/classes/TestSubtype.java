// Exercises the two-tier subtype check: deep class chain (>8, overflows the
// primary_supers display into secondary_supers), interfaces (secondary path),
// and negatives (siblings, unrelated).
public class TestSubtype {
    interface I1 {}
    interface I2 extends I1 {}
    static class C0 {}
    static class C1 extends C0 {}
    static class C2 extends C1 {}
    static class C3 extends C2 {}
    static class C4 extends C3 {}
    static class C5 extends C4 {}
    static class C6 extends C5 {}
    static class C7 extends C6 {}
    static class C8 extends C7 {}     // depth > primary_super_limit(8)
    static class C9 extends C8 implements I2 {}
    static class Other {}

    static int test() {
        Object c9 = new C9();
        // deep primary chain (C9 -> ... -> C0 -> Object), overflow region
        if (!(c9 instanceof C0)) return -1;   // depth 1, overflow secondary
        if (!(c9 instanceof C5)) return -2;
        if (!(c9 instanceof C8)) return -3;
        if (!(c9 instanceof C9)) return -4;   // self
        // interfaces (secondary path)
        if (!(c9 instanceof I1)) return -5;   // transitive superinterface
        if (!(c9 instanceof I2)) return -6;
        // negatives
        if (c9 instanceof Other) return -7;
        Object c5 = new C5();
        if (c5 instanceof C8) return -8;      // ancestor is NOT subtype of descendant
        if (c5 instanceof I1) return -9;       // C5 doesn't implement I1
        // checkcast that must succeed then one that must throw
        C0 ok = (C0) c9;
        if (ok == null) return -10;
        try { Other bad = (Other) c9; return -11; }      // must throw CCE
        catch (ClassCastException e) { /* expected */ }
        return 1;
    }
    public static void main(String[] a){ System.out.println("subtype=" + test()); }
}
