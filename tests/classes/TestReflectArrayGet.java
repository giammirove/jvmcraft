import java.lang.reflect.Array;
import java.util.function.*;

/** java.lang.reflect.Array getters: every getter on every array type, with
 *  the exceptions for bad arguments. test() returns a digest. */
public class TestReflectArrayGet {
    interface Getter { Object get(Object a, int i); }
    static final Getter[] GETTERS = {Array::getBoolean, Array::getByte, Array::getChar, Array::getShort,
        Array::getInt, Array::getLong, Array::getFloat, Array::getDouble, Array::get};
    static final Object[] ARRAYS = {new boolean[] {false, true}, new byte[] {1, -2}, new char[] {'a', '\uFFFE'},
        new short[] {1, -2}, new int[] {1, 0x81234567}, new long[] {1, 0x8123456789ABCDEFL}, new float[] {1, -2.7f},
        new double[] {1, Double.MIN_VALUE}, new String[] {"a", "b"}, new int[][] {{1}, null}, "not an array", null};

    static String run() {
        StringBuilder out = new StringBuilder();
        for (int a = 0; a < ARRAYS.length; a++) {
            for (int g = 0; g < GETTERS.length; g++) {
                out.append(a).append('/').append(g).append(':');
                for (int i : new int[] {1, 2, -1}) {
                    try {
                        Object v = GETTERS[g].get(ARRAYS[a], i);
                        out.append(' ').append(v == null ? "null" : v.getClass().getName() + "=" + (v instanceof Character c ? (int) c : v));
                    } catch (RuntimeException e) {
                        String m = e instanceof NullPointerException ? "" : e.getMessage();
                        out.append(' ').append(e.getClass().getSimpleName()).append('(').append(m).append(')');
                    }
                }
                out.append('\n');
            }
        }
        return out.toString();
    }
    public static int test() { return run().hashCode(); }
    public static void main(String[] a) { System.out.print(run()); System.out.println(test()); }
}
