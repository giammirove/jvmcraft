/** Known numbers of branches, cases, calls and classes, for the profile that code of level 3 collects. */
public class TestC1Profile {
    interface Shape { int area(); }
    record A() implements Shape { public int area() { return 1; } }
    record B() implements Shape { public int area() { return 2; } }
    record C() implements Shape { public int area() { return 3; } }
    static final Shape[] SHAPES = {new A(), new A(), new A(), new A(), new A(), new A(), new B(), new B(), new B(), new C()};
    static final Object[] OBJECTS = {null, "s", null, 1};

    static int small(int i) { return i & 7; }

    static int work(Shape s, Object o, int i) {
        int r = 0;
        if (i % 4 == 0) r += 3;
        for (int j = 0; j < 3; j++) r += j;
        switch (i % 5) {
            case 0: r += 1; break;
            case 1: r += 2; break;
            case 2: r += 5;
        }
        switch (i % 3 * 1000) {
            case 0: r ^= 1; break;
            case 1000: r ^= 2;
        }
        r += s.area();
        r += small(i);
        if (o instanceof String) r += 7;
        return r;
    }

    public static int drive(int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) sum = 31 * sum + work(SHAPES[i % 10], OBJECTS[i % 4], i);
        return sum;
    }

    public static void main(String[] args) { System.out.println(drive(1000)); }
}
