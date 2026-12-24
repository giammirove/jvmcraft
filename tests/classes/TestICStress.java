import java.util.function.*;
import java.util.stream.*;
import java.util.*;

/**
 * Stress tests for IC (Inline Cache) / vtable dispatch.
 * Exercises polymorphic call sites, deep lambda chains, interface dispatch,
 * and patterns that generate many hidden classes at runtime.
 * Each method returns 1 on success.
 */
public class TestICStress {

    // === 1. Polymorphic virtual dispatch ===
    // Multiple classes override same method — IC must handle megamorphic sites.
    static abstract class Shape { abstract int area(); }
    static class Square extends Shape { int s; Square(int s) { this.s = s; } int area() { return s*s; } }
    static class Rect extends Shape { int w, h; Rect(int w, int h) { this.w = w; this.h = h; } int area() { return w*h; } }
    static class Triangle extends Shape { int b, h; Triangle(int b, int h) { this.b = b; this.h = h; } int area() { return b*h/2; } }
    static class Circle extends Shape { int r; Circle(int r) { this.r = r; } int area() { return (int)(3.14*r*r); } }

    public static int testPolymorphicVirtual() {
        Shape[] shapes = new Shape[1000];
        for (int i = 0; i < 1000; i++) {
            switch (i % 4) {
                case 0: shapes[i] = new Square(i); break;
                case 1: shapes[i] = new Rect(i, i+1); break;
                case 2: shapes[i] = new Triangle(i, i+2); break;
                case 3: shapes[i] = new Circle(i); break;
            }
        }
        long sum = 0;
        for (int iter = 0; iter < 100; iter++) {
            for (Shape s : shapes) sum += s.area();
        }
        return sum > 0 ? 1 : -1;
    }

    // === 2. Interface dispatch with many implementors ===
    interface Processor { int process(int x); }
    static class Add1 implements Processor { public int process(int x) { return x + 1; } }
    static class Mul2 implements Processor { public int process(int x) { return x * 2; } }
    static class Sub3 implements Processor { public int process(int x) { return x - 3; } }
    static class Div2 implements Processor { public int process(int x) { return x / 2; } }
    static class Mod7 implements Processor { public int process(int x) { return x % 7; } }

    public static int testInterfaceDispatch() {
        Processor[] procs = { new Add1(), new Mul2(), new Sub3(), new Div2(), new Mod7() };
        int val = 100;
        for (int iter = 0; iter < 10000; iter++) {
            val = procs[iter % 5].process(val);
            if (val == 0) val = 1;
        }
        return val != 0 ? 1 : -1;
    }

    // === 3. Lambda chain generating many hidden classes ===
    public static int testLambdaChain() {
        Function<Integer, Integer> f = x -> x;
        for (int i = 0; i < 50; i++) {
            final Function<Integer, Integer> prev = f;
            f = x -> prev.apply(x) + 1;
        }
        int result = f.apply(0);
        return result == 50 ? 1 : -1;
    }

    // === 4. Deep virtual call chain (exercises frame stack + vtable) ===
    static class Node {
        Node next;
        int val;
        Node(Node next, int val) { this.next = next; this.val = val; }
        int sum() { return val + (next != null ? next.sum() : 0); }
    }

    public static int testDeepVirtualChain() {
        Node head = null;
        for (int i = 0; i < 200; i++) {
            head = new Node(head, i);
        }
        int sum = head.sum();
        return sum == 199*200/2 ? 1 : -1;
    }

    // === 5. Stream pipeline (many lambdas + interface dispatch + hidden classes) ===
    public static int testStreamPipeline() {
        List<Integer> list = new ArrayList<>();
        for (int i = 0; i < 100; i++) list.add(i);

        int sum = list.stream()
            .filter(x -> x % 2 == 0)
            .map(x -> x * 3)
            .filter(x -> x > 10)
            .mapToInt(x -> x)
            .sum();
        return sum > 0 ? 1 : -1;
    }

    // === 6. Repeated stream operations (stress hidden class generation) ===
    public static int testRepeatedStreams() {
        int total = 0;
        for (int i = 0; i < 20; i++) {
            List<String> words = Arrays.asList("hello", "world", "foo", "bar", "baz");
            total += words.stream()
                .map(s -> s.length())
                .filter(n -> n > 3)
                .reduce(0, Integer::sum);
        }
        return total == 20 * 10 ? 1 : -1;  // "hello"(5) + "world"(5) = 10, × 20
    }

    // === 7. Megamorphic interface dispatch (>5 implementors) ===
    interface Animal { String speak(); }
    static class Dog implements Animal { public String speak() { return "woof"; } }
    static class Cat implements Animal { public String speak() { return "meow"; } }
    static class Bird implements Animal { public String speak() { return "tweet"; } }
    static class Fish implements Animal { public String speak() { return "blub"; } }
    static class Snake implements Animal { public String speak() { return "hiss"; } }
    static class Cow implements Animal { public String speak() { return "moo"; } }
    static class Pig implements Animal { public String speak() { return "oink"; } }
    static class Horse implements Animal { public String speak() { return "neigh"; } }

    public static int testMegamorphicInterface() {
        Animal[] zoo = { new Dog(), new Cat(), new Bird(), new Fish(),
                         new Snake(), new Cow(), new Pig(), new Horse() };
        int totalLen = 0;
        for (int iter = 0; iter < 5000; iter++) {
            totalLen += zoo[iter % 8].speak().length();
        }
        return totalLen > 0 ? 1 : -1;
    }

    // === 8. Functional composition (chained andThen/compose) ===
    public static int testFunctionComposition() {
        Function<Integer, Integer> f = Function.identity();
        for (int i = 0; i < 30; i++) {
            f = f.andThen(x -> x + 1);
        }
        int result = f.apply(0);
        return result == 30 ? 1 : -1;
    }

    // === 9. Predicate chain (many lambda hidden classes) ===
    public static int testPredicateChain() {
        Predicate<Integer> p = x -> true;
        for (int i = 0; i < 20; i++) {
            final int threshold = i;
            p = p.and(x -> x > threshold);
        }
        boolean r1 = p.test(25);  // true: 25 > 0,1,2,...,19
        boolean r2 = p.test(10);  // false: 10 is not > 19
        return (r1 && !r2) ? 1 : -1;
    }

    // === 10. HashMap with many different key types (polymorphic equals/hashCode) ===
    public static int testPolymorphicHashMap() {
        Map<Object, Integer> map = new HashMap<>();
        for (int i = 0; i < 500; i++) {
            switch (i % 4) {
                case 0: map.put(Integer.valueOf(i), i); break;
                case 1: map.put("key" + i, i); break;
                case 2: map.put(Long.valueOf(i), i); break;
                case 3: map.put(Double.valueOf(i), i); break;
            }
        }
        int hits = 0;
        for (int i = 0; i < 500; i++) {
            switch (i % 4) {
                case 0: if (map.get(Integer.valueOf(i)) != null) hits++; break;
                case 1: if (map.get("key" + i) != null) hits++; break;
                case 2: if (map.get(Long.valueOf(i)) != null) hits++; break;
                case 3: if (map.get(Double.valueOf(i)) != null) hits++; break;
            }
        }
        return hits == 500 ? 1 : -1;
    }
}
