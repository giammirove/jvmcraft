import java.lang.reflect.Array;
import java.util.Map;

/** Lengths that arrays can't have, and the environment. */
public class TestArrayLimits {
    interface Code { Object run(); }
    static final StringBuilder out = new StringBuilder();
    static void run(String name, Code c) {
        String r;
        try { Object o = c.run(); r = o.getClass().getName() + " " + Array.getLength(o); } catch (Throwable t) { r = t.toString(); }
        out.append(name).append(": ").append(r).append('\n');
    }
    static byte[] bytes(int n) { return new byte[n]; }
    static Object[] objects(int n) { return new String[n]; }

    static String arrays() {
        out.setLength(0);
        int max = Integer.MAX_VALUE;
        for (int n : new int[] {max, max - 1, -1, Integer.MIN_VALUE, 0, 3}) {
            run("byte " + n, () -> bytes(n));
            run("String " + n, () -> objects(n));
            run("reflective int " + n, () -> Array.newInstance(int.class, n));
            run("reflective Object " + n, () -> Array.newInstance(Object.class, n));
            run("[n][2] " + n, () -> new int[n][2]);
            run("[2][n] " + n, () -> new int[2][n]);
            run("[0][n] " + n, () -> new int[0][n]);
            run("[n][-7] " + n, () -> new Object[n][-7]);
            run("reflective [2][n] " + n, () -> Array.newInstance(long.class, 2, n));
            run("reflective [0][n] " + n, () -> Array.newInstance(long.class, 0, n));
        }
        return out.toString();
    }

    /** getenv agrees with the map, for all variables. */
    static String environment() {
        Map<String, String> all = System.getenv();
        for (Map.Entry<String, String> e : all.entrySet())
            if (e.getKey().indexOf('=') >= 0 || !e.getValue().equals(System.getenv(e.getKey()))) return "wrong: " + e;
        return (all.size() > 0) + " " + System.getenv("HOME").equals(System.getProperty("user.home")) + " " + System.getenv("NO_SUCH_VARIABLE");
    }

    public static void main(String[] args) {
        System.out.print(arrays());
        System.out.println(environment());
        for (String name : args) System.out.println(name + "=" + System.getenv(name));
    }
}
