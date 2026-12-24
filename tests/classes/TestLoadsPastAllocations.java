/** Reads of an object behind the allocation of others: C2 knows what is in it. */
public class TestLoadsPastAllocations {
    static class Point { int x, y; Point next; Point(int x, int y) { this.x = x; this.y = y; } }
    static class Named extends Point { String name; Named(int x, String name) { super(x, x + 1); this.name = name; } }
    static Object[] kept = new Object[16];
    static Point last;

    static int two(int i) { Point p = new Point(i, i + 1); Point q = new Point(i + 2, i + 3); kept[i & 15] = p; kept[i + 1 & 15] = q; return p.x * 7 + p.y * 5 + q.x * 3 + q.y; }
    static int argument(Point p, int i) { p.x = i; int[] a = new int[i & 7]; kept[2] = a; Point q = new Point(1, 2); kept[3] = q; return p.x + a.length + q.y; }
    /** What is read is the new object itself. */
    static int same(int i) { Point p = new Point(i, 3); Point q = new Point(i + 1, 4); p.next = q; kept[4] = p; return p.next.x * 10 + p.next.y; }
    static int either(int i) { Point p = new Point(i, 3); Point q = new Point(i + 1, 4); kept[5] = p; kept[6] = q; Point r = (i & 1) == 0 ? p : q; Point s = new Point(9, 9); kept[7] = s; return r.x + s.x; }
    static int zeros(int i) { Point p = new Point(i, 3); int[] a = new int[4]; kept[8] = p; kept[9] = a; Named n = new Named(i, null); kept[10] = n; return a[2] + p.x + (n.name == null ? 1 : 0) + (p.next == null ? 1 : 0); }
    /** The object of the iteration before. */
    static int loop(int n) { Point before = new Point(-1, -2); int sum = 0; for (int i = 0; i < n; i++) { Point p = new Point(i, i * 2); sum += before.x * 3 + before.y; before.y = i; before = p; sum += p.x + before.y; last = p; } return sum; }
    static int stored(int i) { last = new Point(i, 1); Point q = new Point(i, 2); last = q; Point r = new Point(i, 5); kept[11] = r; return last.y; }
    static int constructor(int i) { Named n = new Named(i, new String("n" + (i & 3))); kept[12] = n; Point p = new Point(n.name.length(), n.y); kept[13] = p; return n.x + p.x + p.y + n.name.charAt(1); }

    public static void main(String[] args) {
        long all = 0;
        Point p = new Point(1, 1);
        for (int i = 0; i < 60_000; i++) {
            all = all * 31 + two(i) + argument(p, i) * 3L + same(i) * 5L + either(i) * 7L + zeros(i) * 11L + stored(i) * 13L + constructor(i) * 17L;
            if (i % 50 == 0) all = all * 31 + loop(i % 700);
            if (i % 10_000 == 0) System.out.println(i + " " + all);
        }
        int sum = 0;
        for (Object o : kept) if (o instanceof Point q) sum += q.x * 3 + q.y;
        System.out.println(all + " " + sum);
    }
}
