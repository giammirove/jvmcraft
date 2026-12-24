import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;
import java.util.NoSuchElementException;
import java.util.function.Consumer;

/**
 * Game-server tick patterns: what a server thread does when it ticks many
 * entities of many types. Call-dominated code (small getters, overridden
 * virtual methods over several receiver types, interface calls with several
 * implementers, an iterator protocol, lambdas) rather than arithmetic loops.
 *   HotSpot: java -Xint BenchEntity
 *   JVMCraft: ./target/release/jvmcraft -cp local/benchmarks/classes BenchEntity
 */
public class BenchEntity {

    enum Kind { WALKER, FLYER, SWIMMER, ITEM }

    static final class Pos {
        final int x, y, z;
        Pos(int x, int y, int z) { this.x = x; this.y = y; this.z = z; }
        int getX() { return x; }
        int getY() { return y; }
        int getZ() { return z; }
        Pos offset(int dx, int dy, int dz) { return new Pos(x + dx, y + dy, z + dz); }
    }

    interface Goal {
        boolean canUse(Ent e);
        void step(Ent e);
    }

    static final class WanderGoal implements Goal {
        public boolean canUse(Ent e) { return (e.age() & 3) == 0; }
        public void step(Ent e) { e.moveBy(1, 0, 0); }
    }
    static final class LookGoal implements Goal {
        public boolean canUse(Ent e) { return e.getY() > 10; }
        public void step(Ent e) { e.addScore(e.getX() & 7); }
    }
    static final class FleeGoal implements Goal {
        public boolean canUse(Ent e) { return e.health() < 5; }
        public void step(Ent e) { e.moveBy(-1, 0, -1); }
    }
    static final class FloatGoal implements Goal {
        public boolean canUse(Ent e) { return e.kind() == Kind.SWIMMER; }
        public void step(Ent e) { e.moveBy(0, 1, 0); }
    }

    abstract static class Ent {
        int x, y, z, age, health, score;
        final Goal[] goals;
        Ent(int seed, Goal[] goals) { x = seed; y = 64 + (seed & 15); z = -seed; health = seed % 20; this.goals = goals; }
        int getX() { return x; }
        int getY() { return y; }
        int getZ() { return z; }
        int age() { return age; }
        int health() { return health; }
        void addScore(int s) { score += s; }
        void moveBy(int dx, int dy, int dz) { x += dx; y += dy; z += dz; }
        abstract Kind kind();
        void baseTick() { age++; }
        void tick() {
            baseTick();
            for (Goal g : goals) {
                if (g.canUse(this)) g.step(this);
            }
        }
    }

    static class Walker extends Ent {
        Walker(int s, Goal[] g) { super(s, g); }
        Kind kind() { return Kind.WALKER; }
        void tick() { super.tick(); if (getY() > 70) moveBy(0, -1, 0); }
    }
    static class Zombie extends Walker {
        Zombie(int s, Goal[] g) { super(s, g); }
        void tick() { super.tick(); addScore(1); }
    }
    static class Flyer extends Ent {
        Flyer(int s, Goal[] g) { super(s, g); }
        Kind kind() { return Kind.FLYER; }
        void tick() { super.tick(); moveBy(0, (age() & 1) == 0 ? 1 : -1, 0); }
    }
    static class Swimmer extends Ent {
        Swimmer(int s, Goal[] g) { super(s, g); }
        Kind kind() { return Kind.SWIMMER; }
    }
    static class Fish extends Swimmer {
        Fish(int s, Goal[] g) { super(s, g); }
        void tick() { super.tick(); addScore(getZ() & 1); }
    }
    static class Item extends Ent {
        Item(int s, Goal[] g) { super(s, g); }
        Kind kind() { return Kind.ITEM; }
        void baseTick() { super.baseTick(); health--; }
    }

    /** Cursor over the block positions of a box (the collision-scan pattern). */
    static final class BoxIterator implements Iterator<Pos> {
        final int x0, y0, z0, x1, y1, z1;
        int x, y, z;
        boolean done;
        BoxIterator(Pos a, Pos b) {
            x0 = a.getX(); y0 = a.getY(); z0 = a.getZ();
            x1 = b.getX(); y1 = b.getY(); z1 = b.getZ();
            x = x0; y = y0; z = z0;
        }
        public boolean hasNext() { return !done; }
        public Pos next() {
            if (done) throw new NoSuchElementException();
            Pos p = new Pos(x, y, z);
            if (++x > x1) { x = x0; if (++y > y1) { y = y0; if (++z > z1) done = true; } }
            return p;
        }
    }

    static List<Ent> world(int n) {
        Goal[] land = { new WanderGoal(), new LookGoal(), new FleeGoal() };
        Goal[] water = { new FloatGoal(), new WanderGoal() };
        Goal[] none = {};
        List<Ent> l = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            switch (i % 6) {
                case 0: l.add(new Walker(i, land)); break;
                case 1: l.add(new Zombie(i, land)); break;
                case 2: l.add(new Flyer(i, land)); break;
                case 3: l.add(new Swimmer(i, water)); break;
                case 4: l.add(new Fish(i, water)); break;
                default: l.add(new Item(i, none)); break;
            }
        }
        return l;
    }

    static long checksum(List<Ent> l) {
        long s = 0;
        for (Ent e : l) s = s * 31 + e.x + e.y * 7L + e.z * 13L + e.score + e.age;
        return s;
    }

    // ── virtual_mega: overridden virtual calls over 6 receiver types ─────
    static long virtualMega(int ticks) {
        List<Ent> l = world(600);
        for (int t = 0; t < ticks; t++) {
            for (int i = 0, n = l.size(); i < n; i++) l.get(i).tick();
        }
        return checksum(l);
    }

    // ── kind_switch: enum switch on a virtual result ──────────────────────
    static long kindSwitch(int rounds) {
        List<Ent> l = world(600);
        long s = 0;
        for (int r = 0; r < rounds; r++) {
            for (int i = 0, n = l.size(); i < n; i++) {
                Ent e = l.get(i);
                switch (e.kind()) {
                    case WALKER: s += e.getX(); break;
                    case FLYER: s += e.getY(); break;
                    case SWIMMER: s += e.getZ(); break;
                    default: s += e.kind().ordinal(); break;
                }
            }
        }
        return s;
    }

    // ── iterator_scan: Iterator protocol + small allocations ─────────────
    static long iteratorScan(int boxes) {
        long s = 0;
        for (int b = 0; b < boxes; b++) {
            Pos lo = new Pos(b & 31, 60, -(b & 15));
            Pos hi = lo.offset(2, 3, 2);
            Iterator<Pos> it = new BoxIterator(lo, hi);
            while (it.hasNext()) {
                Pos p = it.next();
                s += p.getX() ^ p.getY() ^ p.getZ();
            }
        }
        return s;
    }

    // ── foreach_lambda: List.forEach with a capturing lambda ─────────────
    static long foreachLambda(int rounds) {
        List<Ent> l = world(600);
        long[] acc = new long[1];
        Consumer<Ent> c = e -> acc[0] += e.getX() + e.health();
        for (int r = 0; r < rounds; r++) l.forEach(c);
        return acc[0];
    }

    public static void main(String[] args) {
        Timing.time("virtual_mega", () -> virtualMega(6000));
        Timing.time("kind_switch", () -> kindSwitch(15000));
        Timing.time("iterator_scan", () -> iteratorScan(200000));
        Timing.time("foreach_lambda", () -> foreachLambda(15000));
    }
}
