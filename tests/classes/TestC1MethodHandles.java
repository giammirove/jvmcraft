import java.lang.invoke.*;
import java.util.function.*;

/** Calls through method handles that are constants, and through others. Prints the same with every JVM. */
public class TestC1MethodHandles {
    interface Shape { int area(int x); default int twice(int x) { return 2 * area(x); } }
    static class Square implements Shape {
        int side = 3;
        public int area(int x) { return side * side + x; }
        final int fixed(int x) { return x - side; }
        private int hidden(int x) { return x ^ side; }
        long wide(long a, double b, int c) { return a * 3 + (long) b + c + side; }
    }
    static class Cube extends Square { public int area(int x) { return 6 * side * side - x; } }

    static int count;
    static int plus(int x) { return x + 1; }
    static byte narrow(int x) { return (byte) x; }
    static boolean odd(int x) { return (x & 1) != 0; }
    static void bump(int x) { count += x; }
    static double mixed(long a, double b, float c, String s) { return a + b * c + s.length(); }
    static int fails(int x) { if (x % 6 == 0) throw new IllegalStateException("six"); return x; }
    static String name(Object o) { return "n" + o; }

    static final MethodHandle PLUS, NARROW, ODD, BUMP, MIXED, FAILS, AREA, TWICE, SHAPE, FIXED, HIDDEN, WIDE, SIDE, SET, NEW, BOUND, INSERTED, CHOICE, CAUGHT, AS_TYPE, SPREAD, DROPPED, NOTHING;
    static final VarHandle SIDES, ELEMENTS;
    static final MutableCallSite CHANGING = new MutableCallSite(MethodType.methodType(int.class, int.class));
    static final MethodHandle INVOKER = CHANGING.dynamicInvoker();
    static MethodHandle variable;
    record Point(int x, String y) { }
    static final Point ORIGIN = new Point(7, "seven");
    static final Square FIRST = new Square(), SECOND = new Cube();

    static {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            Class<?> c = TestC1MethodHandles.class, i = int.class;
            MethodType ii = MethodType.methodType(i, i);
            PLUS = l.findStatic(c, "plus", ii);
            NARROW = l.findStatic(c, "narrow", MethodType.methodType(byte.class, i));
            ODD = l.findStatic(c, "odd", MethodType.methodType(boolean.class, i));
            BUMP = l.findStatic(c, "bump", MethodType.methodType(void.class, i));
            MIXED = l.findStatic(c, "mixed", MethodType.methodType(double.class, long.class, double.class, float.class, String.class));
            FAILS = l.findStatic(c, "fails", ii);
            AREA = l.findVirtual(Square.class, "area", ii);
            TWICE = l.findVirtual(Shape.class, "twice", ii);
            SHAPE = l.findVirtual(Shape.class, "area", ii);
            FIXED = l.findVirtual(Square.class, "fixed", ii);
            HIDDEN = MethodHandles.privateLookupIn(Square.class, l).findVirtual(Square.class, "hidden", ii);
            WIDE = l.findVirtual(Square.class, "wide", MethodType.methodType(long.class, long.class, double.class, i));
            SIDE = l.findGetter(Square.class, "side", i);
            SET = l.findSetter(Square.class, "side", i);
            NEW = l.findConstructor(Cube.class, MethodType.methodType(void.class));
            BOUND = AREA.bindTo(SECOND);
            INSERTED = MethodHandles.insertArguments(MIXED, 1, 2.5, 4f);
            CHOICE = MethodHandles.guardWithTest(ODD, PLUS, NARROW.asType(ii));
            CAUGHT = MethodHandles.catchException(FAILS, IllegalStateException.class, MethodHandles.dropArguments(PLUS, 0, IllegalStateException.class));
            AS_TYPE = PLUS.asType(MethodType.methodType(Object.class, Integer.class));
            SPREAD = MIXED.asSpreader(Object[].class, 4);
            DROPPED = MethodHandles.dropArguments(PLUS, 0, String.class, long.class);
            NOTHING = PLUS.asType(MethodType.methodType(void.class, i));
            SIDES = l.findVarHandle(Square.class, "side", i);
            ELEMENTS = MethodHandles.arrayElementVarHandle(int[].class);
        } catch (ReflectiveOperationException e) { throw new ExceptionInInitializerError(e); }
    }

    static long bits(double d) { return Double.doubleToLongBits(d); }

    static long statics(int i) throws Throwable {
        long r = (int) PLUS.invokeExact(i);
        r = r * 31 + (byte) NARROW.invokeExact(i * 7);
        r = r * 31 + ((boolean) ODD.invokeExact(i) ? 5 : 9);
        BUMP.invokeExact(i);
        NOTHING.invokeExact(i);
        r = r * 31 + bits((double) MIXED.invokeExact((long) i, 0.5, 2f, "abc"));
        r = r * 31 + bits((double) INSERTED.invokeExact((long) i, "four"));
        r = r * 31 + (int) DROPPED.invokeExact("s", 5L, i);
        return r;
    }
    static long members(Square s, int i) throws Throwable {
        long r = (int) AREA.invokeExact(s, i);
        r = r * 31 + (int) SHAPE.invokeExact((Shape) s, i) + (int) TWICE.invokeExact((Shape) s, i);
        r = r * 31 + (int) FIXED.invokeExact(s, i) + (int) HIDDEN.invokeExact(s, i);
        r = r * 31 + (long) WIDE.invokeExact(s, 5L, 1.75, i) + (int) SIDE.invokeExact(s);
        SET.invokeExact(s, 3 + i % 4);
        r = r * 31 + (int) SIDES.get(s) + (int) SIDES.getAndAdd(s, 1) + (SIDES.compareAndSet(s, 3, 4) ? 1 : 0);
        return r * 31 + (int) BOUND.invokeExact(i);
    }
    static long combined(int i, int[] a) throws Throwable {
        long r = (int) CHOICE.invokeExact(i);
        r = r * 31 + (int) CAUGHT.invokeExact(i);
        Object boxed = (Object) AS_TYPE.invokeExact((Integer) i);
        r = r * 31 + (Integer) boxed;
        r = r * 31 + bits((double) SPREAD.invokeExact(new Object[] {(long) i, 1.5, 2f, "x"}));
        r = r * 31 + ((Square) (Cube) NEW.invokeExact()).area(i);
        ELEMENTS.setVolatile(a, i % 4, i);
        r = r * 31 + (int) ELEMENTS.get(a, (i + 1) % 4) + (int) PLUS.invoke((short) i);
        try { r += (int) FAILS.invokeExact(i); } catch (IllegalStateException e) { r += e.getMessage().length(); }
        try { r += (int) AREA.invokeExact((Square) null, i); } catch (NullPointerException e) { r += 11; }
        if (i % 50 == 0) try { r += (long) PLUS.invokeExact(i); } catch (WrongMethodTypeException e) { r += 13; }
        return r;
    }
    static long changing(int i) throws Throwable {
        if (i % 1000 == 0) CHANGING.setTarget(i % 2000 == 0 ? PLUS : FIXED.bindTo(FIRST));
        variable = i % 3 == 0 ? PLUS : i % 3 == 1 ? BOUND : CHOICE;
        return (int) INVOKER.invokeExact(i) * 31L + (int) variable.invokeExact(i);
    }
    static long lambdas(int i) {
        IntUnaryOperator add = x -> x + i, twice = x -> 2 * x;
        Supplier<Square> make = Cube::new;
        Function<Object, String> name = TestC1MethodHandles::name;
        String s = "i" + i + (i % 2 == 0) + (long) i * i + 'c' + 1.5;
        return add.andThen(twice).applyAsInt(3) * 31L + make.get().area(i) + name.apply(i).hashCode() + s.hashCode() + ORIGIN.x() + ORIGIN.y().length()
            + ORIGIN.hashCode() + (ORIGIN.equals(new Point(i % 9, "seven")) ? 1 : 0);
    }

    static long digest(int n) throws Throwable {
        FIRST.side = SECOND.side = 3;
        count = 0;
        long sum = 0;
        int[] a = new int[4];
        for (int i = 0; i < n; i++) {
            sum = sum * 31 + statics(i);
            sum = sum * 31 + members(i % 3 == 0 ? SECOND : FIRST, i);
            sum = sum * 31 + combined(i, a);
            sum = sum * 31 + changing(i) + lambdas(i);
        }
        return sum * 31 + count;
    }
    static String trace() throws Throwable {
        try { return "" + (int) FAILS.invokeExact(6); } catch (IllegalStateException e) {
            StringBuilder s = new StringBuilder(e.getMessage());
            for (StackTraceElement t : e.getStackTrace()) {
                s.append(' ').append(t.getMethodName()).append(':').append(t.getLineNumber());
                if (t.getMethodName().equals("trace")) break;
            }
            return s.toString();
        }
    }

    public static void main(String[] args) throws Throwable {
        int n = args.length > 0 ? Integer.parseInt(args[0]) : 20000;
        System.out.println(digest(n));
        for (int i = 0; i < 300; i++) trace();
        System.out.println(trace());
    }
}
