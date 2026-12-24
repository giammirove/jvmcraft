/** Ints and longs with the values of heap addresses, in locals and on the operand stack, are not touched by a collection. */
public class TestIntsLikeAddresses {
    /** 16 bytes: with a chain of them every 16th address is an object's. */
    static class Node { Node next; Node(Node next) { this.next = next; } }
    static Node head;
    static Object sink;

    /** Young collections that move the chain between the survivor spaces and to the old generation. */
    static int collect() {
        for (int round = 0; round < 3; round++) {
            head = null;
            for (int k = 0; k < 8000; k++) head = new Node(head);
            for (int k = 0; k < 600; k++) sink = new int[128 << 10];
        }
        return 0;
    }

    /** Each frame holds 8 consecutive possible object addresses, as ints and longs, while the innermost one collects. */
    static int check(int a, int depth) {
        int b = a + 16, c = a + 32, d = a + 48;
        long e = (a & 0xFFFFFFFFL) + 64, f = e + 16, g = e + 32, h = e + 48;
        long before = a + (b + (c + (d + (e + (f + (g + h))))));
        int inner = 0;
        long during = a + (b + (c + (d + (e + (f + (g + (h + (inner = depth == 0 ? collect() : check(a + 128, depth - 1)))))))));
        boolean same = b - a == 16 && c - b == 16 && d - c == 16 && e - (d & 0xFFFFFFFFL) == 16 && f - e == 16 && g - f == 16 && h - g == 16;
        return inner + (same && before + inner == during ? 0 : 1);
    }

    public static int run() {
        // From 2 GB, where a heap with compressed references begins.
        int changed = check(0x80000000, 500);
        System.out.println("changed " + changed);
        return changed;
    }
    public static void main(String[] a) { System.out.println("result " + run()); }
}
