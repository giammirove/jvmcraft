/** What NullPointerExceptions say was null. */
public class TestNullPointerMessages {
    int number;
    long wide;
    TestNullPointerMessages next;
    int[][] table;
    static TestNullPointerMessages shared;

    TestNullPointerMessages next() { return next; }
    static String text(Object o, StringBuilder b, long l) { return null; }

    interface Action { Object run(TestNullPointerMessages t, long skip, String s, int i) throws Exception; }

    static void show(Action action) {
        TestNullPointerMessages t = new TestNullPointerMessages();
        try {
            action.run(t, 0, null, 3);
        } catch (Exception e) {
            System.out.println(e.getMessage());
        }
    }

    public static void testFieldsAndCalls() {
        show((t, l, s, i) -> t.next.number);
        show((t, l, s, i) -> t.next.wide = 1);
        show((t, l, s, i) -> t.next().next().next());
        show((t, l, s, i) -> shared.next);
        show((t, l, s, i) -> s.length());
        show((t, l, s, i) -> text(t, null, 5).concat("x"));
        show((t, l, s, i) -> { synchronized (t.next) { return s; } });
        show((t, l, s, i) -> { throw null; });
        show((t, l, s, i) -> { throw new NullPointerException(); });
        show((t, l, s, i) -> { throw new NullPointerException("own"); });
    }

    public static void testArrays() {
        show((t, l, s, i) -> t.table[i][-1]);
        show((t, l, s, i) -> { t.table = new int[4][]; return t.table[i][i + 1]; });
        show((t, l, s, i) -> { t.table = new int[4][]; return t.table[t.number][300]++; });
        show((t, l, s, i) -> { t.table = new int[4][]; return t.table[2].length; });
        show((t, l, s, i) -> { double[] d = null; return d[0] = 1; });
        show((t, l, s, i) -> { String[] a = i > 2 ? null : new String[1]; a[0] = s; return a; });
    }

    /** The message is that of the first stack trace. */
    public static void testLaterStackTrace() {
        try {
            shared.next = null;
        } catch (NullPointerException e) {
            e.fillInStackTrace();
            System.out.println(e.getMessage());
        }
        NullPointerException made = new NullPointerException();
        made.fillInStackTrace();
        System.out.println(made.getMessage());
    }
}
