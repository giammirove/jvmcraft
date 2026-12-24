/**
 * Lives in default package next to the unpacked Minecraft .class files
 * (fbd, fbv, fbk, fbu, fbn, fbr, jn, jn$a, fbs, etc.). Reproduces the
 * Minecraft Blocks.<clinit> NPE at fbd.a:42 by calling the Mojang
 * `Shapes.box(...)` factory (mapped to `fbs.a(d,d,d,d,d,d)`) which
 * internally constructs an `ArrayVoxelShape` (fbd), then invokes
 * `fbd.a(jn$a.X)` — the same path that NPEs in the live server.
 *
 * If our JVM mishandles the invokevirtual→ireturn round trip for
 * inherited methods (Enum.ordinal() resolved on jn$a) — same bug shape
 * proven by the park.log dump — this test will NPE identically.
 *
 * Return codes:
 *   1 — call returned a non-null DoubleList for all three axes (success).
 *   2 — DoubleList was null for some axis (call returned but result wrong).
 *   3 — caught NPE (the Minecraft bug exactly).
 *   4 — caught any other Throwable.
 */
public class TestMcArrayVoxelShape {

    /**
     * Direct call into Shapes.box → fbd.a(jn$a). Same bytecode shape as
     * fbd.a:42 in the live server.
     *
     * NOTE: javac doesn't let us name `jn$a` as a type literal in source
     * (the `$` confuses the parser). We side-step by getting an Axis
     * via `jn.a.o()` — Direction.NORTH.getAxis() — which returns Z.
     * Calling shape.a(thatAxis) goes through the same fbd.a override.
     */
    public static int reproduce() {
        try {
            fbv shape = fbs.a(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
            // jn.a..jn.f are the 6 Direction constants. Each .o() returns
            // the Axis (jn$a). Iterating all 6 hits all 3 Axis values.
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            for (int i = 0; i < dirs.length; i++) {
                Object dl = shape.a(dirs[i].o());
                if (dl == null) return 2;
            }
            return 1;
        } catch (NullPointerException npe) {
            return 3;
        } catch (Throwable t) {
            return 4;
        }
    }

    /**
     * Direct unit test of the `fbk.c(jn$a)` consistency invariant — the
     * invariant our static analysis says MUST hold but the Minecraft
     * IndexOutOfBoundsException implies is being violated.
     *
     * Java semantics: `fbk.c(axis)` returns one of `this.a/b/c` depending
     * on axis, by virtue of `axis.a(this.a, this.b, this.c)` where
     * `jn$a$1.a(x,y,z)=x`, `jn$a$2.a(x,y,z)=y`, `jn$a$3.a(x,y,z)=z`. So:
     *   c(X) == this.a
     *   c(Y) == this.b
     *   c(Z) == this.c
     *
     * If our JVM has any bug in the invokevirtual chain on per-constant
     * enum subclasses (jn$a$1/$2/$3), or in instance-field access on the
     * fbk receiver, the assertions below trip.
     *
     * Codes:
     *   1 — all 3 axes return the expected component.
     *   2 — c(X) wrong.
     *   3 — c(Y) wrong.
     *   4 — c(Z) wrong.
     *   5 — caught Throwable.
     */
    public static int testFbkAxisConsistency() {
        try {
            // fbe is the simplest concrete fbk. Its (int,int,int) ctor
            // delegates to fbk(int,int,int) which sets a=x, b=y, c=z.
            fbe k = new fbe(7, 11, 13);
            // Get axis constants via Direction; jn.a.o() == Z, etc., so
            // pull all three distinct axes via different directions.
            // But to be robust, use jn$a directly via reflection-free path:
            // Direction.UP.getAxis() == Y; Direction.NORTH.getAxis() == Z;
            // Direction.WEST.getAxis() == X.
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            int gotX = -1, gotY = -1, gotZ = -1;
            for (int i = 0; i < dirs.length; i++) {
                jn d = dirs[i];
                int got = k.c(d.o());
                // Determine which axis d.o() represents by comparing to known constants.
                // We don't know the exact mapping, so collect all 3 distinct values.
                if (gotX == -1) gotX = got;
                else if (got != gotX && gotY == -1) gotY = got;
                else if (got != gotX && got != gotY && gotZ == -1) gotZ = got;
            }
            // The three distinct values returned must be a permutation of {7,11,13}.
            // Sort and check.
            int[] sorted = { gotX, gotY, gotZ };
            java.util.Arrays.sort(sorted);
            if (sorted[0] != 7) return 2;
            if (sorted[1] != 11) return 3;
            if (sorted[2] != 13) return 4;
            return 1;
        } catch (Throwable t) {
            return 5;
        }
    }

    /**
     * End-to-end repro that mirrors the failing Minecraft path:
     *   ayz.a(0, c(axis)+1, predicate) where the predicate body is
     *   `dload < this.a(axis, idx)` and `this.a(axis, idx)` calls
     *   `this.a(axis).getDouble(idx)`.
     *
     * The ENTIRE failing chain in fbv.a:144 / fbv.a:62 is exercised
     * by calling shape.b(axis), shape.b(axis), shape.c(axis) — the
     * "min/max" methods on fbv that internally do binary search.
     *
     * Codes:
     *   1 — all axis-min/max queries returned consistent finite values.
     *   2 — got NaN/Infinity unexpectedly.
     *   3 — caught IndexOutOfBoundsException (the Minecraft bug).
     *   4 — caught any other Throwable.
     */
    /**
     * Direct repro of the failing Minecraft path. The stack trace was:
     *   ... fbv.a:190 → fbv.b:209 → fbv.a:144 → ayz.a:632 → fbv$$Lambda
     *       → fbv.a:144 → fbv.a:62 → DoubleArrayList.getDouble(3)
     *
     * `fbv.a(Ljn;)Lfbv;` (line 190) is the "rotate shape by Direction"
     * entry — it calls `fbv.b(Ljn;)Lfbv;` (line 209) which builds a
     * rotated shape by querying min/max along axes (the binary search).
     *
     * This is the actual call chain that fails in Blocks.<clinit>. The
     * simple shape.b(axis)/c(axis) test above goes through a shorter
     * path that doesn't trip the bug.
     *
     * Codes:
     *   1 — all 6 directions returned non-null rotated shapes.
     *   2 — got null shape unexpectedly.
     *   3 — caught IndexOutOfBoundsException (THE Minecraft bug).
     *   4 — caught any other Throwable.
     */
    /**
     * Direct call to fbv.a(jn$a, double):I — the binary-search wrapper
     * (line 144 outer). This is the failing method per the Minecraft
     * stack trace. Calling it directly should reproduce the
     * IndexOutOfBoundsException without needing the full
     * `shape.a(jn)` chain (which depends on MethodHandleNatives).
     *
     * NOTE: this method is `protected`, so we need to call it through
     * a same-package or subclass context. Since TestMcArrayVoxelShape
     * is in the default package and fbv is too, we can call it directly.
     *
     * Codes:
     *   1 — all axis x boundary calls returned a finite int.
     *   2 — got Integer.MIN_VALUE / unexpected sentinel.
     *   3 — caught IndexOutOfBoundsException (THE bug).
     *   4 — caught any other Throwable.
     */
    /**
     * Stress test: prime MH/lambda machinery with unrelated lambda usage,
     * then hammer fbv.a(jn$a, double):I to try to trigger the capture bug
     * we see in the live Minecraft trace. The Minecraft trace shows the
     * 2nd invocation onward has corrupted captured `axis` — so just calling
     * fbv.a:144 twice in a row should be enough IF the bug isn't dependent
     * on specific upstream state.
     *
     * Codes:
     *   1 — all calls returned consistent finite ints.
     *   2 — got an IndexOutOfBoundsException (THE Minecraft bug).
     *   3 — got NaN-equivalent.
     *   4 — caught any other Throwable.
     */
    public static int testShapeBinarySearchPrimed() {
        try {
            // No lambda primer — JVM::mock can't bootstrap MethodHandleNatives.
            // Just invoke fbv.a(jn$a, double):I many times in succession to
            // see if pure call-count + axis variation reproduces the bug.
            fbv shape = fbs.a(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            double[] ds = { 0.0000001, 0.9999999, 0.5, 0.25, 0.75 };
            for (int round = 0; round < 5; round++) {
                for (int i = 0; i < dirs.length; i++) {
                    for (int j = 0; j < ds.length; j++) {
                        // line 144 outer
                        int idx = shape.a(dirs[i].o(), ds[j]);
                        if (idx == Integer.MIN_VALUE) return 3;
                    }
                }
            }
            return 1;
        } catch (IndexOutOfBoundsException ioob) {
            return 2;
        } catch (Throwable t) {
            return 4;
        }
    }

    public static int testShapeBinarySearchDirect() {
        try {
            fbv shape = fbs.a(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            // Try various double boundaries to hit the binary search hard.
            double[] ds = { 0.0, 0.5, 0.9999999, 1.0E-7, 0.999, 0.001 };
            for (int i = 0; i < dirs.length; i++) {
                for (int j = 0; j < ds.length; j++) {
                    int idx = shape.a(dirs[i].o(), ds[j]);
                    if (idx == Integer.MIN_VALUE) return 2;
                }
            }
            return 1;
        } catch (IndexOutOfBoundsException ioob) {
            return 3;
        } catch (Throwable t) {
            return 4;
        }
    }

    public static int testShapeRotateByDirection() {
        try {
            fbv shape = fbs.a(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            for (int i = 0; i < dirs.length; i++) {
                fbv rotated = shape.a(dirs[i]);
                if (rotated == null) return 2;
            }
            return 1;
        } catch (IndexOutOfBoundsException ioob) {
            return 3;
        } catch (Throwable t) {
            return 4;
        }
    }

    public static int testShapeBinarySearch() {
        try {
            fbv shape = fbs.a(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
            jn[] dirs = { jn.a, jn.b, jn.c, jn.d, jn.e, jn.f };
            for (int i = 0; i < dirs.length; i++) {
                // fbv.b(jn$a) — the "min along axis" method (line 30).
                // It calls fbv.a(jn$a, int) at line 62, the failing site.
                double min = shape.b(dirs[i].o());
                double max = shape.c(dirs[i].o());
                if (Double.isNaN(min) || Double.isNaN(max)) return 2;
            }
            return 1;
        } catch (IndexOutOfBoundsException ioob) {
            return 3;
        } catch (Throwable t) {
            return 4;
        }
    }
}
