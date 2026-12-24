/**
 * Compiled code that calls the only implementation of a method directly, until a class is
 * loaded that overrides it: also in loops that are running, in this and in other threads.
 * Prints the same with every JVM.
 */
public class TestC1Dependencies {
    static class Animal {
        int legs() { return 4; }
        int twice() { return 2 * legs(); }
    }
    static class Dog extends Animal { }
    static class Bird extends Animal {
        @Override int legs() { return 2; }
    }
    abstract static class Shape {
        abstract int area(int x);
        final int areas(int n) {
            int sum = 0;
            for (int i = 0; i < n; i++) sum += area(i);
            return sum;
        }
    }
    static class Square extends Shape {
        @Override int area(int x) { return x * x; }
    }
    static class Line extends Shape {
        @Override int area(int x) { return 0; }
    }
    static class Node {
        Node next;
        int value() { return 1; }
        static int sum(Node n) { return n == null ? 0 : n.value() + sum(n.next); }
    }
    static class Late extends Node {
        @Override int value() { return 100; }
    }

    static Animal make(boolean bird) { return bird ? new Bird() : new Dog(); }

    /** The class is loaded while the loop runs. */
    static int loop(int n) {
        Animal a = make(false);
        int sum = 0;
        for (int i = 0; i < n; i++) {
            if (i == n / 2) a = make(true);
            sum += a.legs() + a.twice();
        }
        return sum;
    }

    static int walk(int n, boolean late) {
        Node list = null;
        for (int i = 0; i < 50; i++) {
            Node node = late && i % 10 == 0 ? new Late() : new Node();
            node.next = list;
            list = node;
        }
        int sum = 0;
        for (int i = 0; i < n; i++) sum += Node.sum(list);
        return sum;
    }

    static volatile Step step;
    static volatile int seen;
    static class Step { int size() { return 1; } }
    static class BigStep extends Step { @Override int size() { return 1000; } }

    static int follow() {
        int last = 0;
        while (last != 1000) { last = step.size(); seen++; }
        return last;
    }

    static void otherThread() throws InterruptedException {
        step = new Step();
        int[] result = new int[2];
        Thread[] threads = new Thread[result.length];
        for (int i = 0; i < threads.length; i++) {
            int id = i;
            threads[i] = new Thread(() -> result[id] = follow());
            threads[i].start();
        }
        while (seen < 200_000) Thread.onSpinWait();
        step = new BigStep();
        for (Thread t : threads) t.join();
        System.out.println("followed " + result[0] + " " + result[1]);
    }

    public static void main(String[] args) throws InterruptedException {
        System.out.println(loop(300_000));
        Shape square = new Square();
        int sum = 0;
        for (int i = 0; i < 2000; i++) sum += square.areas(100);
        System.out.println(sum + " " + new Line().areas(1000) + " " + square.areas(10));
        System.out.println(walk(5000, false) + " " + walk(5000, true) + " " + walk(10, false));
        otherThread();
    }
}
