// Exercises the resolved-instanceof fast path (hot_instanceof reading
// caller.resolved_klasses[index] + ptr-based is_subtype_of). Each instanceof
// callsite is hit in a loop so the first execution populates the CP klass
// cache and subsequent ones take the fast path — the test only returns 1 if
// the fast path's verdict matches the JLS semantics on every iteration.
public class TestInstanceofFast {

    interface Shape {}
    static class Base {}
    static class Mid extends Base implements Shape {}
    static class Leaf extends Mid {}
    static class Other {}            // unrelated, no common ancestor but Object

    // True subtype across the hierarchy, evaluated many times (fast path).
    static int subtypeTrue() {
        Object o = new Leaf();
        int ok = 0;
        for (int i = 0; i < 1000; i++) {
            if (o instanceof Base) ok++;   // Leaf <: Mid <: Base  -> true
            if (o instanceof Mid)  ok++;   // true
            if (o instanceof Leaf) ok++;   // true (identity)
        }
        return ok == 3000 ? 1 : 0;
    }

    // Non-subtype: must be false on every iteration (fast path returns 0).
    static int nonSubtypeFalse() {
        Object o = new Other();
        int bad = 0;
        for (int i = 0; i < 1000; i++) {
            if (o instanceof Base) bad++;  // Other is NOT a Base -> false
            if (o instanceof Mid)  bad++;  // false
        }
        return bad == 0 ? 1 : 0;
    }

    // Interface check (Mid implements Shape) repeated.
    static int interfaceCheck() {
        Object o = new Leaf();
        Object n = new Other();
        int ok = 0;
        for (int i = 0; i < 1000; i++) {
            if (o instanceof Shape) ok++;   // Leaf <: Mid implements Shape -> true
            if (!(n instanceof Shape)) ok++; // Other not Shape -> true
        }
        return ok == 2000 ? 1 : 0;
    }

    // null instanceof X is always false, in a loop.
    static int nullAlwaysFalse() {
        Object o = null;
        int bad = 0;
        for (int i = 0; i < 1000; i++) {
            if (o instanceof Base) bad++;
        }
        return bad == 0 ? 1 : 0;
    }

    // Array receiver: the fast path skips arrays (super_depth_if_built is None
    // for array klasses), so these exercise the slow path. Covers JVMS §6.5
    // array subtyping: reference-element covariance holds, but a primitive
    // array is NOT a subtype of Object[] (or any reference array).
    static int arrayReceiver() {
        Object a = new int[4];
        Object s = new String[2];
        int ok = 0;
        for (int i = 0; i < 1000; i++) {
            if (a instanceof int[]) ok++;             // true
            if (s instanceof Object[]) ok++;          // String[] <: Object[] -> true
            if (!(a instanceof Object[])) ok++;       // int[] is NOT Object[] -> true
            if (a instanceof Object) ok++;            // any array <: Object -> true
        }
        return ok == 4000 ? 1 : 0;
    }

    // checkcast shares the same check_type array logic: casting int[] to
    // Object[] must throw ClassCastException; String[] -> Object[] must work.
    static int arrayCheckcast() {
        Object i = new int[4];
        Object s = new String[2];
        int ok = 0;
        // valid: String[] -> Object[]
        Object[] up = (Object[]) s;
        if (up.length == 2) ok++;
        // invalid: int[] -> Object[] must throw CCE
        try {
            Object[] bad = (Object[]) i;
            if (bad != null) ok += 100; // unreachable
        } catch (ClassCastException e) {
            ok++;
        }
        return ok == 2 ? 1 : 0;
    }

    // Same callsite, alternating receiver types (cache must not mis-serve a
    // stale verdict — the cached entry is the TARGET klass, not the receiver).
    static int alternatingReceiver() {
        Object[] objs = { new Leaf(), new Other(), new Mid(), new Base() };
        int trues = 0;
        for (int i = 0; i < 1000; i++) {
            Object o = objs[i & 3];
            if (o instanceof Mid) trues++;   // true for Leaf,Mid; false for Other,Base
        }
        // per 4-cycle: Leaf(T), Other(F), Mid(T), Base(F) -> 2 trues per 4 iters
        return trues == 500 ? 1 : 0;
    }
}
