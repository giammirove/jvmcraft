import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/**
 * Calls whose receiver's class C1 finds out: new objects, constants, casts, and interfaces
 * that one class implements, until another one does. Prints the same with every JVM.
 */
public class TestC1Receivers {
    interface Shape { int sides(); default int twice() { return sides() * 2; } }
    interface Solid extends Shape { int faces(); }
    static class Square implements Shape { int size = 1; public int sides() { return 4 * size; } }
    static final class BigSquare extends Square { public int sides() { return 40; } public int twice() { return 81; } }
    static final class Triangle implements Shape { public int sides() { return 3; } }
    static class Cube implements Solid { public int sides() { return 12; } public int faces() { return 6; } }
    static final class Pyramid implements Solid { public int sides() { return 8; } public int faces() { return 5; } }

    interface Counter { int next(int x); }
    static abstract class Base implements Counter { public int next(int x) { return x + step(); } abstract int step(); }
    static final class One extends Base { int step() { return 1; } }
    static final class Two extends Base { int step() { return 2; } }
    static final class Other implements Counter { public int next(int x) { return x * 3; } }

    static final Square CONSTANT = new Square();
    static final Shape CONSTANT_SHAPE = CONSTANT;
    static final Object[] OBJECTS = {"text", 7, 'c'};

    static int shape(Shape s) { return s.sides() + s.twice(); }
    static int solid(Solid s) { return s.faces() * 100 + s.sides() + s.twice(); }
    static int count(Counter c, int x) { return c.next(x); }
    static int cast(Object o) { return o instanceof Square ? ((Square) o).sides() + ((Shape) o).twice() : -1; }
    static int constants() { return CONSTANT.sides() + CONSTANT_SHAPE.twice() + CONSTANT_SHAPE.sides(); }
    static int fresh(int i) {
        Square s = new Square();
        s.size = i;
        Shape t = new Triangle();
        return s.sides() + t.twice() + OBJECTS[i % 3].toString().length() + new int[i].getClass().hashCode() * 0;
    }

    /** Passes any object as a Shape: only calls check that. */
    static final MethodHandle AS_SHAPE;
    static {
        AS_SHAPE = MethodHandles.explicitCastArguments(MethodHandles.identity(Object.class), MethodType.methodType(Shape.class, Object.class));
    }
    static String wrong(Object o) {
        try {
            return "" + shape((Shape) AS_SHAPE.invokeExact(o));
        } catch (IncompatibleClassChangeError | NullPointerException e) {
            return e.getClass().getSimpleName() + (e instanceof NullPointerException ? "" : e.getMessage().replaceAll(" \\(.*", ""));
        } catch (Throwable e) { throw new AssertionError(e); }
    }

    static long run(int n, Shape shape, Solid solid, Counter counter) {
        long h = 0;
        for (int i = 0; i < n; i++)
            h = h * 31 + shape(shape) + solid(solid) + count(counter, i) + cast(i % 3 == 0 ? "no" : shape) + constants() + fresh(i % 50);
        return h;
    }

    static long digest(int n, boolean several) {
        return several ? run(n, new Triangle(), new Cube(), new Other()) : run(n, new Square(), new Cube(), new One());
    }

    // super calls of a method that several interfaces declare: the most specific one is meant.
    interface AnyPick { default int pick(int x) { return x + 1; } }
    interface TriplePick extends AnyPick { default int pick(int x) { return x * 3; } }
    interface PlainPick extends AnyPick { }
    interface BothPicks extends PlainPick, TriplePick { }
    static class Picker implements BothPicks { public int pick(int x) { return BothPicks.super.pick(x) ^ 5; } }

    static int picks(int n) {
        Picker picker = new Picker();
        int h = 0;
        for (int i = 0; i < n; i++) h = h * 31 + picker.pick(i);
        return h;
    }

    /** One call whose receivers change, from one class to three, on several threads. */
    static int changing(Shape[] shapes, int n) {
        int h = 0;
        for (int i = 0; i < n; i++) h = h * 31 + shape(shapes[i < n / 2 ? 0 : i % shapes.length]);
        return h;
    }

    static void changing(int n) throws InterruptedException {
        int[] r = new int[4];
        Thread[] threads = new Thread[r.length];
        for (int t = 0; t < threads.length; t++) {
            int id = t;
            Shape[] shapes = id % 2 == 0 ? new Shape[] { new Square(), new Triangle(), new BigSquare() } : new Shape[] { new Triangle(), new Square() };
            threads[t] = new Thread(() -> r[id] = changing(shapes, n));
            threads[t].start();
        }
        for (Thread thread : threads) thread.join();
        System.out.println(java.util.Arrays.toString(r));
    }

    public static void main(String[] args) throws InterruptedException {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        Square square = new Square();
        Cube cube = new Cube();
        System.out.println(digest(n, false));
        System.out.println(picks(n));
        System.out.println(wrong(square) + " " + wrong("text") + " " + wrong(null) + " " + wrong(new int[1]));
        for (int i = 0; i < n; i++) wrong(i % 10 == 0 ? "text" : square);
        System.out.println(run(n, square, cube, new One()));
        System.out.println(run(n, square, cube, new Two()));
        System.out.println(run(n, new BigSquare(), cube, new One()));
        System.out.println(digest(n, true));
        System.out.println(run(n, square, new Pyramid(), new Two()));
        System.out.println(wrong(new Triangle()) + " " + wrong("text"));
        changing(n);
    }
}
