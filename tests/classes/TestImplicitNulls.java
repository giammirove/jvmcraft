/** Null comes where compiled code has only seen objects: each access finds it by itself. */
public class TestImplicitNulls {
    static class Node { int number; long wide; double real; Object ref; Node next; byte small; Node(int n) { number = n; wide = n * 3L; real = n / 2.0; ref = this; small = (byte) n; } }
    static class Sub extends Node { int more; Sub(int n) { super(n); more = 7 * n; } }
    interface Shape { int area(); }
    static class Square implements Shape { int side = 3; public int area() { return side * side; } }
    static final class Circle implements Shape { int r = 2; public int area() { return 3 * r * r; } }
    static class Far { long a0,a1,a2,a3,a4,a5,a6,a7,a8,a9; int last = 5; }

    static int trace;

    static int readInt(Node n, int x) { int y = x * 31; trace = y; return n.number + y; }
    static long readLong(Node n) { return n.wide * 5; }
    static double readDouble(Node n, double d) { return d + n.real; }
    static int readByte(Node n) { return n.small; }
    static Object readRef(Node n) { return n.ref; }
    static int readFar(Far f) { return f.last; }
    static int chain(Node n) { return n.next.next.number; }
    static void write(Node n, int x) { trace++; n.number = x; n.wide = x; }
    static void writeRef(Node n, Object o) { n.ref = o; }
    static int addTo(Node n, int x) { n.number += x; return n.number; }
    static int length(int[] a) { return a.length; }
    static int element(int[] a, int i) { return a[i]; }
    static void store(int[] a, int i, int x) { a[i] = x; }
    static Object objElement(Object[] a, int i) { return a[i]; }
    static int cast(Object o) { return ((Sub) o).more; }
    static boolean isSub(Object o) { return o instanceof Sub; }
    static int isShape(Object o) { return o instanceof Shape s ? s.area() : -1; }
    static int exact(Object o) { return o instanceof Circle c ? c.r : -2; }
    static Object castOnly(Object o) { return (Sub) o; }
    static int call(Shape s) { return s.area(); }
    static int locked(Node n) { synchronized (n) { return n.number; } }
    static int caught(Node n, int x) {
        int sum = x;
        for (int i = 0; i < 4; i++) {
            sum += i;
            try { sum += n.number; } catch (NullPointerException e) { sum = sum * 10 + i; n = new Node(i); }
        }
        return sum;
    }
    static int sum(Node[] nodes, int from) {
        int sum = from;
        try { for (Node n : nodes) { sum += n.number; n.small = 1; } } catch (NullPointerException e) { return -sum; }
        return sum;
    }
    /** What isn't allocated yet, and what the interpreter needs. */
    static int escaping(Node n, int x) {
        Node local = new Node(x);
        try { local.number += n.number; } catch (NullPointerException e) { return local.number + 1000 + (int) local.wide; }
        return local.number;
    }
    static int tested(Node n) { if (n == null) return -5; return n.number; }

    interface Case { Object run(Object o); }
    static String attempt(Case c, Object o) {
        try { return String.valueOf(c.run(o)); }
        catch (NullPointerException e) { StackTraceElement at = e.getStackTrace()[0]; return "NPE in " + at.getMethodName() + ":" + at.getLineNumber(); }
        catch (ClassCastException e) { return "CCE"; }
    }

    public static void main(String[] args) {
        Node node = new Sub(4); node.next = new Node(5); node.next.next = new Node(6);
        Node broken = new Node(1); broken.next = new Node(2);
        Node[] nodes = {new Node(1), new Node(2), new Node(3)}, holes = {new Node(1), null, new Node(3)};
        int[] ints = {1, 2, 3};
        Object[] refs = {"a", "b"};
        Case[] cases = {
            o -> readInt((Node) o, 3), o -> readLong((Node) o), o -> readDouble((Node) o, 1.5), o -> readByte((Node) o),
            o -> readRef((Node) o) == o, o -> chain((Node) o), o -> { write((Node) o, 9); return trace > 0; },
            o -> { writeRef((Node) o, o); return 1; }, o -> addTo((Node) o, 0), o -> cast(o), o -> isSub(o), o -> castOnly(o) == o,
            o -> locked((Node) o), o -> caught((Node) o, 2), o -> escaping((Node) o, 8), o -> tested((Node) o),
        };
        Case[] arrays = {o -> length((int[]) o), o -> element((int[]) o, 1), o -> { store((int[]) o, 2, 7); return 7; }};
        Case[] shapes = {o -> isShape(o), o -> exact(o), o -> call((Shape) o)};
        Shape[] all = {new Square(), new Circle()};
        Far far = new Far();
        for (int round = 0; round < 4; round++) {
            for (int i = 0; i < 30_000; i++) {
                for (Case c : cases) c.run(node);
                for (Case c : arrays) c.run(ints);
                for (Case c : shapes) c.run(all[i & 1]);
                readFar(far); objElement(refs, 1); sum(nodes, i);
            }
            for (int again = 0; again < 3; again++) {
                for (int i = 0; i < cases.length; i++) System.out.println(round + " case " + i + ": " + attempt(cases[i], null));
                System.out.println(attempt(cases[5], broken) + " " + attempt(cases[9], broken) + " " + attempt(cases[10], broken));
                for (Case c : arrays) System.out.println("array: " + attempt(c, null));
                for (Case c : shapes) System.out.println("shape: " + attempt(c, null) + " " + attempt(c, all[1]));
                System.out.println(attempt(o -> readFar((Far) o), null) + " " + attempt(o -> objElement((Object[]) o, 0), null));
                System.out.println(sum(holes, 5) + " " + sum(nodes, 5));
            }
            // Many: the code is made again, and throws itself.
            int thrown = 0;
            for (int i = 0; i < 20_000; i++) { try { readInt(i % 3 == 0 ? null : node, i); } catch (NullPointerException e) { thrown++; } }
            System.out.println("thrown " + thrown + ", trace " + trace);
        }
    }
}
