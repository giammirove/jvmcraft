/** What C2 does without: boxes, invariant tests in loops, loops that only count. */
public class TestBoxesAndLoops {
    static int[] filled = new int[256];
    static Object kept;

    static int throughBoxes(int from, int to) {
        int sum = 0;
        for (int i = from; i < to; i++) {
            Integer box = i;
            sum += box * 3;
            if (i == to - 1) kept = box;
        }
        return sum;
    }
    static long sumInBox(int n) {
        Long sum = 0L;
        for (int i = 0; i < n; i++) sum += i;
        return sum;
    }
    static int small(byte b, short s, char c) {
        Byte x = b; Short y = s; Character z = c;
        return x + y + z;
    }
    /** A box that only the interpreter needs, where a cast fails: small ones are the cached ones. */
    static String boxInState(int i, Object o) {
        Integer box = i;
        Integer again = i;
        String s;
        try { s = (String) o; } catch (ClassCastException e) { s = "no string"; }
        return s + " " + box + " " + (box == again) + " " + (box == Integer.valueOf(i));
    }
    static int compare(Comparable<Integer> with, int n) {
        int sum = 0;
        for (int i = -200; i < n; i++) sum += with.compareTo(i);
        return sum;
    }
    static int unswitched(int[] a, int kind, int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            a[i] = kind < 3 ? i : kind < 5 ? -i : kind < 7 ? 7 : 0;
            sum += a[i];
        }
        return sum;
    }
    static int parallel(int n, int step) {
        int j = 5, k = -3;
        long l = 1L << 40;
        for (int i = 0; i < n; i++) { j += 3; k -= 7; l += 1L << 33; }
        for (int i = n; i > 0; i -= 2) { j -= 4; }
        return j ^ k ^ (int) (l >> 20) ^ step;
    }
    static int emptyLoop(int from, int to) {
        int i = from;
        do { i++; } while (i < to);
        int j = to;
        for (; j > from; j -= 3) { }
        int k = from;
        while (k < to) k += 7;
        return i * 31 + j * 7 + k;
    }
    static int inRange(int i) {
        int r = 0;
        for (int k = 0; k < 10; k++) {
            int v = i + k;
            if (v >= -5 && v <= 9) r += filled[v + 5]; else r -= v;
        }
        return r;
    }

    public static void main(String[] args) {
        for (int i = 0; i < filled.length; i++) filled[i] = i * i;
        int[] a = new int[300];
        long all = 0;
        for (int round = 0; round < 30_000; round++) {
            all = all * 31 + throughBoxes(round % 300 - 150, round % 300 - 100);
            all = all * 31 + sumInBox(round % 40);
            all = all * 31 + small((byte) round, (short) (round * 3), (char) (round * 7));
            all = all * 31 + compare(round % 50 - 25, round % 60);
            all = all * 31 + unswitched(a, round % 9, 1 + round % 300);
            all = all * 31 + parallel(round % 100, round);
            all = all * 31 + emptyLoop(round % 17 - 8, round % 50 - 20);
            all = all * 31 + inRange(round % 40 - 20);
            if (round < 29_000) boxInState(round % 400 - 200, "s");
            else if (round % 97 == 0) System.out.println(boxInState(round % 400 - 200, round % 2 == 0 ? "s" : round));
        }
        System.out.println(all + " " + kept);
        for (int i : new int[] { Integer.MIN_VALUE, -129, -128, 127, 128, Integer.MAX_VALUE - 10 })
            System.out.println(inRange(i) + " " + throughBoxes(i, i + 2) + " " + boxInState(i, i) + " " + (kept == Integer.valueOf(i + 1)));
        System.out.println(emptyLoop(Integer.MAX_VALUE - 20, Integer.MAX_VALUE - 7) + " " + emptyLoop(5, 5) + " " + emptyLoop(9, -9));
    }
}
