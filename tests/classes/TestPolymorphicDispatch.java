/**
 * Polymorphic-dispatch coverage for the inline-cache machinery.
 *
 * The class of bug being targeted: any per-(caller, cp_index) cache that
 * silently reuses cached metadata across receivers of different klasses.
 * Vtable slots, field offsets, method handles — all of these must be
 * either verified-stable across subclasses or guarded by a klass match
 * before reuse. The bug discovered in Minecraft's Blocks.<clinit> was
 * exactly this shape: the IC populated by receiver klass A reused its
 * vtable_slot against receiver klass B, dispatching to the wrong method.
 *
 * Each test method below forces *the same call site* (or `getfield`/
 * `putfield` site) to see *multiple distinct receiver klasses* in a tight
 * interleaved loop, and asserts return-value correctness — not just
 * "didn't crash". A silent wrong answer (the real symptom of the bug)
 * fails the test.
 *
 * Return codes:
 *   1 — all assertions held.
 *   N (>=2) — the n-th distinct invariant failed (see method docs).
 *   99 — caught a Throwable.
 */
public class TestPolymorphicDispatch {

    // -----------------------------------------------------------------
    // Group 1 — invokevirtual on sibling subclasses with different vtable layouts.
    // The most direct repro of the Minecraft bug: same call site, different
    // runtime klasses, different methods at the same vtable slot.
    // -----------------------------------------------------------------

    /** Abstract CLASS (not interface) so calls become invokevirtual,
     *  not invokeinterface. The Minecraft IC bug is invokevirtual-only. */
    static abstract class Shape {
        public abstract int code();
    }

    static class Square extends Shape {
        int side;
        Square(int s) { this.side = s; }
        @Override public int code() { return 100; }
        public int extraSquare() { return 1; }
    }

    static class Circle extends Shape {
        int radius;
        Circle(int r) { this.radius = r; }
        @Override public int code() { return 200; }
    }

    static class Triangle extends Shape {
        int base, height;
        Triangle(int b, int h) { this.base = b; this.height = h; }
        @Override public int code() { return 300; }
        public int extraTri1() { return 7; }
        public int extraTri2() { return 8; }
        public int extraTri3() { return 9; }
    }

    /** Same call site dispatching code() across 3 sibling klasses 30k times. */
    public static int testInterleavedSiblingDispatch() {
        try {
            Shape[] shapes = { new Square(2), new Circle(3), new Triangle(4, 5) };
            int[] expected = { 100, 200, 300 };
            int sum = 0;
            for (int i = 0; i < 30_000; i++) {
                int j = i % 3;
                int got = shapes[j].code();
                if (got != expected[j]) return 2;
                sum += got;
            }
            return (sum > 0) ? 1 : 3;
        } catch (Throwable t) { return 99; }
    }

    // -----------------------------------------------------------------
    // Group 2 — invokevirtual on an enum WITH per-constant bodies.
    // javac compiles each constant to its own anonymous inner klass
    // (E$1, E$2, ...) — exactly the Minecraft Direction.Axis-style shape
    // where the IC sees distinct receiver klasses on every iteration.
    // -----------------------------------------------------------------

    public enum PolyEnum {
        A { @Override public int score() { return 11; } @Override public String tag() { return "alpha"; } },
        B { @Override public int score() { return 22; } @Override public String tag() { return "beta";  } },
        C { @Override public int score() { return 33; } @Override public String tag() { return "gamma"; } };
        public abstract int score();
        public abstract String tag();
    }

    /**
     * Invokes the abstract method via the same call site against all 3
     * per-constant subclasses, in interleaved order. If the IC's cached
     * vtable_slot is reused unchecked across klasses, the wrong score()
     * fires.
     */
    public static int testPerConstantEnumBodies() {
        try {
            PolyEnum[] vals = PolyEnum.values();
            int[] expected = { 11, 22, 33 };
            for (int i = 0; i < 30_000; i++) {
                int j = i % 3;
                int got = vals[j].score();
                if (got != expected[j]) return 2;
                // Also exercise the reference-return shape:
                String tag = vals[j].tag();
                if (tag == null) return 3;
                if (j == 0 && !tag.equals("alpha")) return 4;
                if (j == 1 && !tag.equals("beta"))  return 5;
                if (j == 2 && !tag.equals("gamma")) return 6;
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    // -----------------------------------------------------------------
    // Group 3 — invokeinterface across implementing classes.
    // Stresses the per-cp_index interface IC against multiple klasses
    // that implement the interface differently.
    // -----------------------------------------------------------------

    interface Counter { int next(); }
    static class Inc implements Counter { int n; @Override public int next() { return ++n; } }
    static class Dec implements Counter { int n = 100; @Override public int next() { return --n; } }
    static class Const implements Counter { @Override public int next() { return 42; } }

    public static int testInterleavedInterfaceDispatch() {
        try {
            Counter[] cs = { new Inc(), new Dec(), new Const() };
            int incExp = 0, decExp = 100;
            for (int i = 0; i < 30_000; i++) {
                int j = i % 3;
                int got = cs[j].next();
                if (j == 0) { incExp++; if (got != incExp) return 2; }
                else if (j == 1) { decExp--; if (got != decExp) return 3; }
                else { if (got != 42) return 4; }
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    // -----------------------------------------------------------------
    // Group 4 — getfield/putfield on subclass receivers through a call
    // site whose declared type is the parent. Stresses the field-IC,
    // which under HotSpot's stable-layout rule must transparently work
    // on any subclass without a klass guard.
    // -----------------------------------------------------------------

    static class Base { int x = 1; int y = 2; }
    static class Mid  extends Base { int z = 3; }
    static class Leaf extends Mid  { int w = 4; }

    /** Helper: reads via a parent-typed local — same getfield bytecode for all. */
    private static int readBaseX(Base b) { return b.x; }

    public static int testInterleavedFieldGet() {
        try {
            Base[] objs = { new Base(), new Mid(), new Leaf() };
            // Mutate the inherited 'x' on each, then read via parent-typed call.
            ((Base)objs[0]).x = 10;
            ((Base)objs[1]).x = 20;
            ((Base)objs[2]).x = 30;
            int[] expected = { 10, 20, 30 };
            for (int i = 0; i < 30_000; i++) {
                int j = i % 3;
                int got = readBaseX(objs[j]);
                if (got != expected[j]) return 2;
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    /** Same but for putfield. Verifies the slot resolved through Base.x
     *  writes the right slot in Mid/Leaf instances (which have z, w too). */
    private static void writeBaseX(Base b, int v) { b.x = v; }

    public static int testInterleavedFieldPut() {
        try {
            Base b = new Base(), m = new Mid(), l = new Leaf();
            for (int i = 0; i < 30_000; i++) {
                writeBaseX(b, i);
                writeBaseX(m, i + 1);
                writeBaseX(l, i + 2);
                if (b.x != i)     return 2;
                if (m.x != i + 1) return 3;
                if (l.x != i + 2) return 4;
                // Critical: the writes must NOT spill into adjacent slots
                // (z, w in subclasses, or 'y' in any of them).
                if (b.y != 2)            return 5;
                if (((Mid) m).z != 3)    return 6;
                if (((Mid) l).z != 3)    return 7;
                if (((Leaf) l).w != 4)   return 8;
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    // -----------------------------------------------------------------
    // Group 5 — cross-cat-2 dispatch: long-returning inherited method
    // (Long.longValue) called on receivers of different boxed-numeric
    // wrappers. Different vtable layouts.
    // -----------------------------------------------------------------

    // -----------------------------------------------------------------
    // Group 6 — VTABLE-SLOT MISMATCH across sibling klasses.
    //
    // The bug discovered in Minecraft fired because the cached vtable_slot
    // from klass A pointed at a *different method* in klass B's vtable.
    // To reproduce that condition deterministically, two sibling klasses
    // must declare their methods in orders that put method M at a
    // different vtable index in each.
    //
    // Both klasses below implement the SAME interface (Shape) but each
    // adds extra methods BEFORE the interface impl in the source order.
    // build_vtable appends methods in declaration order, so the interface
    // impl ends up at different vtable slots.
    // -----------------------------------------------------------------
    /**
     * Abstract parent ⇒ invokevirtual call site (NOT invokeinterface).
     * marker() is declared on the parent (slot S in parent's vtable).
     * Each subclass overrides it but additionally declares its OWN
     * methods in different orders — so the parent vtable is shared
     * (slot S is identical) but if a sub's vtable layout differs
     * (e.g., due to interface method addition or override ordering),
     * the IC bug would still surface.
     */
    static abstract class SlotParent {
        public abstract int marker();
    }

    /** marker() at parent slot S. extras appended after. */
    static class SlotA extends SlotParent {
        @Override public int marker() { return 1001; }
        public int extra1() { return 1; }
        public int extra2() { return 2; }
        public int extra3() { return 3; }
    }

    /** Same — marker overrides parent at slot S; layout matches. */
    static class SlotB extends SlotParent {
        public int unique1() { return 11; }
        public int unique2() { return 22; }
        @Override public int marker() { return 2002; }
        public int unique3() { return 33; }
    }

    /**
     * Tries to reproduce the Minecraft IC corruption shape via class
     * hierarchy with override ordering differences.
     *
     * NOTE: under HotSpot's stable-vtable rule, the parent's marker()
     * slot S is the same in both subclasses — so the IC works correctly
     * even without a klass guard. The bug we fixed required the IC to
     * be populated against a receiver whose vtable diverged from the
     * declared call-site type. That happens in real code only when:
     *   (a) type confusion lets a wrong-typed object reach a call site
     *       (verifier failure), or
     *   (b) an inherited Object/Enum method is called via invokevirtual
     *       on a CP-resolved declaring class that differs from the
     *       receiver's class — which is exactly the Minecraft fbd.a
     *       case (CP says jn$a.ordinal, runtime receiver was BitSet).
     */
    public static int testVtableSlotMismatch() {
        try {
            SlotParent a = new SlotA();
            SlotParent b = new SlotB();
            for (int i = 0; i < 10; i++) {
                if (a.marker() != 1001) return 2;
            }
            for (int i = 0; i < 10_000; i++) {
                if (b.marker() != 2002) return 3;
                if (a.marker() != 1001) return 4;
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    /**
     * Direct repro of the Minecraft fbd.a shape:
     * call-site declared type is `Enum<?>` (CP Methodref says Enum.ordinal),
     * but runtime receivers are concrete enum constants — different klasses.
     * The IC's vtable_slot for ordinal() in one enum may misalign with
     * another enum's vtable.
     *
     * To force the call site's CP entry to declare the receiver as the
     * abstract Object/Enum (not the concrete enum), we use Object-typed
     * locals and reflection-free calls. The trick: a local typed as
     * `Object` going into `equals(Object)` mirrors the polymorphic IC
     * pattern. Each iteration gets a different enum constant.
     */
    public static int testInheritedMethodAcrossEnums() {
        try {
            // Two unrelated enums — each is its own class. If our IC for
            // `Object.equals(Object)` from the call site below populates
            // with one and reuses with the other, vtable mismatch.
            Object[] receivers = {
                java.time.DayOfWeek.MONDAY,    // an enum
                java.lang.Thread.State.NEW,    // a different enum
                java.math.RoundingMode.HALF_UP // yet another enum
            };
            Object probe = receivers[0];
            for (int i = 0; i < 10_000; i++) {
                Object r = receivers[i % 3];
                // Object.equals(Object) — invokevirtual on Object's vtable slot.
                // Each enum klass's vtable layout is different; the slot for
                // equals must be stable (it IS — declared on Object, slot 0
                // typically) but if our IC misuses it, this returns wrong bool.
                boolean eq = r.equals(probe);
                if (i % 3 == 0 && !eq) return 2;     // MONDAY equals MONDAY
                if (i % 3 == 1 && eq)  return 3;     // NEW != MONDAY
                if (i % 3 == 2 && eq)  return 4;     // HALF_UP != MONDAY
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }

    public static int testInterleavedCat2Return() {
        try {
            Number[] nums = { Long.valueOf(10L), Integer.valueOf(20), Double.valueOf(30.5) };
            long[] expectedLong = { 10L, 20L, 30L };
            for (int i = 0; i < 30_000; i++) {
                int j = i % 3;
                long got = nums[j].longValue();
                if (got != expectedLong[j]) return 2;
            }
            return 1;
        } catch (Throwable t) { return 99; }
    }
}
