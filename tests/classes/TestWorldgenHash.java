import java.util.*;
// Driver for the worldgen recursive-hashCode regression test (see
// tests/language.rs). Reproduces the DataFixerUpper shape that
// stalls Minecraft worldgen: recursive hashCode over a deeply-SHARED record graph.
public class TestWorldgenHash {
    interface N { int h(Map<N,Integer> memo); }
    record Leaf(int v) implements N {
        public int h(Map<N,Integer> memo) { return v; }
    }
    record Fork(N a, N b) implements N {
        public int h(Map<N,Integer> memo) {
            Integer c = memo.get(this);
            if (c != null) return c;
            int r = 31 * a.h(memo) + b.h(memo);
            memo.put(this, r);
            return r;
        }
    }

    // Memoized recursion over a 2^40-shaped shared DAG: O(depth) with a working
    // IdentityHashMap cache (must finish instantly). Exercises record hashCode via
    // ObjectMethods + IdentityHashMap identity keying + field caching.
    public static int testMemoizedDagHashCode() {
        N cur = new Leaf(1);
        for (int i = 0; i < 40; i++) cur = new Fork(cur, cur);
        Map<N,Integer> memo = new IdentityHashMap<>();
        int h = cur.h(memo);
        int h2 = cur.h(new IdentityHashMap<>());      // deterministic
        if (h != h2) return -1;
        if (memo.size() != 40) return -2;             // O(depth), NOT 2^40
        return 1;
    }

    // Plain record hashCode() (invokedynamic ObjectMethods.hashCombiner, UNmemoized)
    // over a modest shared DAG — depth 16 = 65536 hashCode calls. Bounded work that a
    // correct VM does in well under a second; a pathological per-call regression
    // (indy re-link / MH-dispatch loop) explodes it and the harness watchdog fires.
    record F2(Object a, Object b) {}
    public static int testRecordHashCodeBounded() {
        Object cur = Integer.valueOf(1);
        for (int i = 0; i < 16; i++) cur = new F2(cur, cur);
        int h = cur.hashCode();
        if (h != cur.hashCode()) return -1;           // consistent
        return 1;
    }

    // === Structural (non-identity) dedup of records with DOUBLE (cat-2) fields ===
    // This mirrors Minecraft worldgen's DensityFunctions$Ap2.mapAll far more precisely
    // than the IdentityHashMap tests above. Ap2 is a record (enum, DF f, DF g, double,
    // double); mapAll rebuilds `visitor.apply(create(type, f.mapAll(v), g.mapAll(v)))`
    // with NO dedup at the create site — so on a shared DAG the ONLY thing that keeps the
    // node count bounded is a visitor that MEMOIZES already-transformed sub-DFs, keyed by
    // STRUCTURAL record equality (equals/hashCode over the double fields). If our VM's
    // record equals/hashCode over cat-2 (double) components is wrong (the cat-2 stride bug
    // family), a HashMap/HashSet memo NEVER hits → mapAll re-creates every diamond →
    // O(2^depth) new nodes + unbounded hashCode calls == the observed worldgen blowup.
    // The IdentityHashMap tests can't catch this: identity keys never invoke record
    // equals/hashCode. This test does, over a shared DAG, and asserts the memo collapses it.
    interface DF { DF mapAll(java.util.function.UnaryOperator<DF> v); }
    record Leaf2(double x) implements DF {
        public DF mapAll(java.util.function.UnaryOperator<DF> v) { return v.apply(this); }
    }
    // Ap2-shaped: two DF children + two double fields, like DensityFunctions$Ap2.
    record Ap2(DF f, DF g, double min, double max) implements DF {
        public DF mapAll(java.util.function.UnaryOperator<DF> v) {
            return v.apply(new Ap2(f.mapAll(v), g.mapAll(v), min, max));
        }
    }

    // Memoizing visitor keyed by STRUCTURAL record equality (HashMap, not identity).
    // Real MC's mapAll dedup relies on exactly this: equal sub-DFs collapse to one node.
    static int structuralDedupNodeCount() {
        DF cur = new Leaf2(1.0);
        // Depth 13: bounded work on BOTH VMs. Ap2.mapAll recurses into both children
        // BEFORE the visitor memoizes, so mapAll CALLS are 2^(depth+1) (~16k here) even
        // though NODES CREATED is linear (depth+1). HotSpot -Xint does depth-13 in ~160ms;
        // our interpreter in well under the 30s watchdog. (Depth 20 is ~24s on HotSpot
        // itself — that is inherent exponential work, NOT a VM divergence, so it is NOT a
        // valid livelock signal and is deliberately avoided here.) The node-count assert
        // still verifies the structural memo (record equals/hashCode over double fields)
        // collapses the shared DAG correctly.
        for (int i = 0; i < 13; i++) cur = new Ap2(cur, cur, i, i + 0.5); // shared DAG, depth 13
        final int[] created = {0};
        final java.util.HashMap<DF, DF> memo = new java.util.HashMap<>();
        java.util.function.UnaryOperator<DF> visitor = new java.util.function.UnaryOperator<DF>() {
            public DF apply(DF d) {
                DF hit = memo.get(d);        // structural lookup — uses record equals/hashCode
                if (hit != null) return hit; // memo HIT collapses the diamond
                created[0]++;
                memo.put(d, d);
                return d;
            }
        };
        cur.mapAll(visitor);
        return created[0];
    }

    // With a working structural memo, mapAll over a depth-13 shared DAG visits O(depth)
    // DISTINCT nodes: 1 leaf + 13 Ap2 levels == 14. If record equals/hashCode over the
    // double fields were broken, the memo would never hit and node count would explode
    // toward 2^13 (~8k) — but the assert here is the exact 1:1 pin (== 14) on the memo's
    // correctness, and the bounded call count keeps it a fast, honest regression signal.
    public static int testStructuralDedupBounded() {
        int n = structuralDedupNodeCount();
        if (n != 14) return -n;    // negative reports the actual (blown-up) count
        return 1;
    }

    // === Isolation probes: record equals / hashCode over DOUBLE (cat-2) fields ===
    // No recursion, no hang — return codes so we can see EXACTLY which primitive is wrong.
    record D2(double a, double b) {}
    record Mixed(Object o, double a, double b) {}

    // 1 if two structurally-equal double-field records are .equals(); else 0.
    public static int probeDoubleRecordEquals() {
        D2 p = new D2(3.0, 4.5), q = new D2(3.0, 4.5);
        return p.equals(q) ? 1 : 0;
    }
    // 1 if their hashCodes match; else 0.
    public static int probeDoubleRecordHashEq() {
        D2 p = new D2(3.0, 4.5), q = new D2(3.0, 4.5);
        return p.hashCode() == q.hashCode() ? 1 : 0;
    }
    // 1 if a HashMap keyed by a double-field record finds an equal key; else 0.
    public static int probeDoubleRecordMapGet() {
        java.util.HashMap<D2, Integer> m = new java.util.HashMap<>();
        m.put(new D2(3.0, 4.5), 7);
        Integer v = m.get(new D2(3.0, 4.5));
        return (v != null && v == 7) ? 1 : 0;
    }
    // Same, for the exact Ap2 shape (ref, ref, double, double).
    public static int probeMixedRecordMapGet() {
        java.util.HashMap<Mixed, Integer> m = new java.util.HashMap<>();
        m.put(new Mixed("k", 3.0, 4.5), 7);
        Integer v = m.get(new Mixed("k", 3.0, 4.5));
        return (v != null && v == 7) ? 1 : 0;
    }

    // Nested records: a record whose component is ANOTHER record (recursive structural
    // equals/hashCode). This is the shape mapAll actually dedups (Ap2 whose children are
    // Ap2/Leaf2). Uses double fields at every level.
    record Nested(D2 inner, double top) {}
    public static int probeNestedRecordMapGet() {
        java.util.HashMap<Nested, Integer> m = new java.util.HashMap<>();
        m.put(new Nested(new D2(3.0, 4.5), 9.0), 7);
        Integer v = m.get(new Nested(new D2(3.0, 4.5), 9.0));
        return (v != null && v == 7) ? 1 : 0;
    }
    // Same but with SHARED child identity on one side (like memoized mapAll output):
    // the "get" key reuses the exact child object the "put" key held.
    public static int probeNestedSharedChildMapGet() {
        D2 shared = new D2(3.0, 4.5);
        java.util.HashMap<Nested, Integer> m = new java.util.HashMap<>();
        m.put(new Nested(shared, 9.0), 7);
        Integer v = m.get(new Nested(shared, 9.0));   // same child ref, new outer record
        return (v != null && v == 7) ? 1 : 0;
    }

    public static void main(String[] a) {
        System.out.println("nestedMapGet=" + probeNestedRecordMapGet()
            + " nestedSharedMapGet=" + probeNestedSharedChildMapGet());
        System.out.println("dblEquals=" + probeDoubleRecordEquals()
            + " dblHashEq=" + probeDoubleRecordHashEq()
            + " dblMapGet=" + probeDoubleRecordMapGet()
            + " mixedMapGet=" + probeMixedRecordMapGet());
        System.out.println("memo=" + testMemoizedDagHashCode()
            + " bounded=" + testRecordHashCodeBounded()
            + " structural=" + testStructuralDedupBounded()
            + " (nodes=" + structuralDedupNodeCount() + ")");
    }
}
