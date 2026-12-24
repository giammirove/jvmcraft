import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Array;
import java.nio.*;
import java.util.*;

/** Every element type through every way of reaching an array element. Prints
 *  one line per check, to compare with HotSpot; test() returns a digest. */
public class TestPackedArrays {
    static final StringBuilder out = new StringBuilder();
    static void p(String name, Object v) { out.append(name).append('=').append(v).append('\n'); }

    static void bytecodes() {
        for (int n : new int[] {0, 1, 2, 3, 7, 8, 9, 15, 16, 17, 31, 33}) {
            boolean[] z = new boolean[n]; byte[] b = new byte[n]; char[] c = new char[n]; short[] s = new short[n];
            int[] i = new int[n]; float[] f = new float[n]; long[] j = new long[n]; double[] d = new double[n];
            Object[] o = new Object[n]; byte[] guard = new byte[8];
            for (int k = 0; k < n; k++) {
                z[k] = (k & 1) == 0; b[k] = (byte) (k * 37 - 100); c[k] = (char) (0xFFF0 + k); s[k] = (short) (k * 4001 - 30000);
                i[k] = k * 0x12345678; f[k] = -k / 3f; j[k] = k * 0x123456789ABCDEFL; d[k] = -k / 7d; o[k] = "s" + k;
            }
            p("bc" + n, Arrays.toString(z) + Arrays.toString(b) + Arrays.toString(c).length() + Arrays.toString(s)
                + Arrays.toString(i) + Arrays.toString(f) + Arrays.toString(j) + Arrays.toString(d) + Arrays.toString(o)
                + Arrays.toString(guard));
            p("hash" + n, Arrays.hashCode(z) + "," + Arrays.hashCode(b) + "," + Arrays.hashCode(c) + "," + Arrays.hashCode(s)
                + "," + Arrays.hashCode(i) + "," + Arrays.hashCode(f) + "," + Arrays.hashCode(j) + "," + Arrays.hashCode(d)
                + "," + Arrays.hashCode(o));
            p("clone" + n, Arrays.equals(z, z.clone()) + "" + Arrays.equals(b, b.clone()) + Arrays.equals(c, c.clone())
                + Arrays.equals(s, s.clone()) + Arrays.equals(i, i.clone()) + Arrays.equals(f, f.clone())
                + Arrays.equals(j, j.clone()) + Arrays.equals(d, d.clone()) + Arrays.equals(o, o.clone()));
        }
        byte[] b = new byte[2]; char[] c = new char[1]; short[] s = new short[1];
        b[0] = (byte) 200; c[0] = (char) -1; s[0] = (short) 40000; b[1]--;
        p("narrow", b[0] + " " + b[1] + " " + (int) c[0] + " " + s[0]);
        float[] f = {Float.NaN, -0f, Float.MIN_VALUE}; double[] d = {Double.NaN, -0d, Double.MIN_VALUE};
        p("fp", Arrays.toString(f) + Arrays.toString(d));
        int[][][] m = new int[2][3][4]; byte[][] mb = new byte[3][5]; long[][] ml = new long[2][];
        m[1][2][3] = 7; mb[2][4] = -9; mb[1][0] = 5;
        p("multi", Arrays.deepToString(m) + Arrays.deepToString(mb) + Arrays.deepToString(ml));
        try { b[2] = 1; } catch (ArrayIndexOutOfBoundsException e) { p("aioobe", e.getMessage()); }
    }

    static void copies() {
        Object[] arrays = {new boolean[20], new byte[20], new char[20], new short[20], new int[20], new float[20],
            new long[20], new double[20], new String[20]};
        for (Object a : arrays) {
            for (int k = 0; k < 20; k++) {
                if (a instanceof boolean[] z) z[k] = k % 3 == 0;
                else if (a instanceof String[] t) t[k] = "v" + k;
                else if (a instanceof char[] c) c[k] = (char) ('a' + k);
                else if (a instanceof byte[] || a instanceof short[]) { if (a instanceof byte[] x) x[k] = (byte) (k * 11); else ((short[]) a)[k] = (short) (k * 1111); }
                else if (a instanceof int[] x) x[k] = k * 100001;
                else if (a instanceof float[] x) x[k] = k * 1.5f;
                else if (a instanceof long[] x) x[k] = k * 10000000001L;
                else ((double[]) a)[k] = k * 2.25;
            }
            StringBuilder r = new StringBuilder();
            System.arraycopy(a, 0, a, 3, 13); show(r, a);
            System.arraycopy(a, 5, a, 1, 11); show(r, a);
            Object other = Array.newInstance(a.getClass().getComponentType(), 20);
            System.arraycopy(a, 7, other, 2, 9); show(r, other);
            p("copy " + a.getClass().getName(), r);
        }
        try { System.arraycopy(new int[2], 0, new long[2], 0, 1); } catch (ArrayStoreException e) { p("ase", e.getMessage()); }
        byte[] big = new byte[3_000_001]; big[big.length - 1] = 42; big[1_500_000] = 7;
        byte[] grown = Arrays.copyOf(big, 3_000_009);
        p("big", grown[3_000_000] + " " + grown[1_500_000] + " " + grown[3_000_008] + " " + Arrays.hashCode(grown));
    }
    static void show(StringBuilder r, Object a) {
        for (int k = 0; k < Array.getLength(a); k++) r.append(a instanceof boolean[] z ? z[k] : a instanceof char[] c ? c[k]
            : a instanceof byte[] b ? b[k] : a instanceof short[] s ? s[k] : Array.get(a, k)).append(' ');
        r.append('|');
    }

    static void views() {
        for (ByteOrder order : new ByteOrder[] {ByteOrder.BIG_ENDIAN, ByteOrder.LITTLE_ENDIAN}) {
            byte[] b = new byte[41];
            ByteBuffer buf = ByteBuffer.wrap(b).order(order);
            buf.put((byte) 1).putInt(0x01020384).putLong(0x1122334455667788L).putShort((short) -2).putChar('\u20AC')
                .putFloat(3.5f).putDouble(-Math.PI);
            p("bb " + order, Arrays.toString(b));
            buf.flip();
            p("bbget " + order, buf.get() + " " + buf.getInt() + " " + buf.getLong() + " " + buf.getShort() + " "
                + (int) buf.getChar() + " " + buf.getFloat() + " " + buf.getDouble());
            ByteBuffer direct = ByteBuffer.allocateDirect(41).order(order);
            direct.put(b); direct.flip();
            byte[] back = new byte[45]; direct.get(back, 3, 41);
            p("direct " + order, Arrays.toString(back));
            int[] ints = new int[5]; ByteBuffer.wrap(b).order(order).asIntBuffer().get(ints);
            direct.clear(); direct.asIntBuffer().put(ints, 1, 3); direct.asIntBuffer().get(ints, 0, 4);
            p("intbuf " + order, Arrays.toString(ints));
            long[] longs = new long[3]; direct.asLongBuffer().get(longs, 1, 2);
            char[] chars = new char[4]; direct.asCharBuffer().get(chars, 1, 3);
            p("other " + order, Arrays.toString(longs) + (int) chars[1] + "," + (int) chars[3]);
            VarHandle vi = MethodHandles.byteArrayViewVarHandle(int[].class, order);
            VarHandle vj = MethodHandles.byteArrayViewVarHandle(long[].class, order);
            vi.set(b, 3, 0xCAFEBABE); vj.set(b, 9, -3L);
            p("vh " + order, (int) vi.get(b, 3) + " " + (long) vj.get(b, 9) + Arrays.toString(b));
        }
    }

    static void handles() {
        byte[] b = {1, 2, 3, 4}; short[] s = {1, 2, 3}; char[] c = {'a', 'b', 'c'}; boolean[] z = new boolean[3];
        int[] i = {5, 6, 7}; long[] j = {5, 6, 7}; String[] t = {"x", "y", "z"}; float[] f = {1, 2, 3}; double[] d = {1, 2, 3};
        VarHandle vb = MethodHandles.arrayElementVarHandle(byte[].class), vs = MethodHandles.arrayElementVarHandle(short[].class),
            vc = MethodHandles.arrayElementVarHandle(char[].class), vz = MethodHandles.arrayElementVarHandle(boolean[].class),
            vi = MethodHandles.arrayElementVarHandle(int[].class), vj = MethodHandles.arrayElementVarHandle(long[].class),
            vt = MethodHandles.arrayElementVarHandle(String[].class), vf = MethodHandles.arrayElementVarHandle(float[].class),
            vd = MethodHandles.arrayElementVarHandle(double[].class);
        p("cas", vb.compareAndSet(b, 1, (byte) 2, (byte) -7) + " " + vb.compareAndSet(b, 2, (byte) 9, (byte) 1) + " "
            + vs.compareAndSet(s, 1, (short) 2, (short) -7) + " " + vc.compareAndSet(c, 2, 'c', '\uFFFF') + " "
            + vz.compareAndSet(z, 1, false, true) + " " + vi.compareAndSet(i, 1, 6, -6) + " " + vj.compareAndSet(j, 1, 6L, -6L) + " "
            + vt.compareAndSet(t, 1, "y", "w") + " " + vi.compareAndSet(i, 1, 6, 1));
        p("add", (byte) vb.getAndAdd(b, 3, (byte) 125) + " " + (short) vs.getAndAdd(s, 2, (short) 1) + " "
            + (int) vi.getAndAdd(i, 2, 10) + " " + (long) vj.getAndAdd(j, 2, 10L) + " " + (int) vi.getAndBitwiseOr(i, 0, 64));
        vf.setVolatile(f, 1, 9.5f); vd.setVolatile(d, 1, 9.25); vb.setVolatile(b, 0, (byte) -1); vt.setRelease(t, 0, "r");
        p("vol", (float) vf.getVolatile(f, 1) + " " + (double) vd.getAcquire(d, 1) + " " + (byte) vb.getVolatile(b, 0) + " " + (String) vt.getVolatile(t, 0));
        p("after", Arrays.toString(b) + Arrays.toString(s) + (int) c[0] + (int) c[1] + (int) c[2] + Arrays.toString(z) + Arrays.toString(i)
            + Arrays.toString(j) + Arrays.toString(t) + Arrays.toString(f) + Arrays.toString(d));
        Array.setByte(b, 0, (byte) 3); Array.setChar(c, 0, 'q'); Array.setInt(j, 0, -8); Array.setFloat(d, 0, 0.5f); Array.setBoolean(z, 0, true);
        p("reflect", b[0] + " " + c[0] + " " + j[0] + " " + d[0] + " " + z[0]);
    }

    static void unsafe() throws Exception {
        java.lang.reflect.Field uf = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
        uf.setAccessible(true);
        sun.misc.Unsafe u = (sun.misc.Unsafe) uf.get(null);
        p("offsets", sun.misc.Unsafe.ARRAY_BYTE_BASE_OFFSET + " " + sun.misc.Unsafe.ARRAY_LONG_BASE_OFFSET + " "
            + sun.misc.Unsafe.ARRAY_BYTE_INDEX_SCALE + sun.misc.Unsafe.ARRAY_CHAR_INDEX_SCALE + sun.misc.Unsafe.ARRAY_INT_INDEX_SCALE
            + sun.misc.Unsafe.ARRAY_DOUBLE_INDEX_SCALE);
        long base = sun.misc.Unsafe.ARRAY_INT_BASE_OFFSET;
        int[] i = {1, 2, 3, 4, 5, 6};
        u.setMemory(i, base + 4, 8, (byte) 0x7F);
        p("setMemory", Arrays.toString(i));
        long[] j = new long[3];
        u.copyMemory(i, base + 8, j, sun.misc.Unsafe.ARRAY_LONG_BASE_OFFSET + 8, 16);
        p("copyMemory", Arrays.toString(j));
        p("mixed", u.getLong(i, base + 8) + " " + u.getByte(i, base + 4) + " " + u.getShort(j, base + 8) + " " + u.getInt(j, base + 12));
        u.putShort(i, base + 2, (short) -1); u.putDouble(j, base, 1.5); u.putFloat(i, base + 20, 2f);
        p("puts", Arrays.toString(i) + Arrays.toString(j));
        long mem = u.allocateMemory(32);
        u.setMemory(mem, 32, (byte) 1); u.copyMemory(i, base, null, mem + 4, 20);
        p("native", u.getInt(mem) + " " + u.getInt(mem + 4) + " " + u.getLong(mem + 24) + " " + u.getBoolean(null, mem));
        u.freeMemory(mem);
    }

    static void text() {
        String latin = "caf\u00e9 \u00ff", wide = "\u20ac\ud83d\ude00z";
        p("str", latin.hashCode() + " " + wide.hashCode() + " " + latin.length() + " " + wide.length() + " " + (latin + wide).toUpperCase()
            + " " + wide.indexOf('z') + " " + Arrays.toString(wide.getBytes(java.nio.charset.StandardCharsets.UTF_8))
            + " " + new String(latin.toCharArray()).equals(latin) + " " + new StringBuilder(wide).reverse());
        java.math.BigInteger x = new java.math.BigInteger("123456789012345678901234567890123456789012345678901234567890");
        p("big", x.multiply(x).add(x).shiftLeft(77).mod(java.math.BigInteger.valueOf(1000000007)) + " " + x.pow(9).hashCode());
        int[] sorted = new Random(5).ints(500).toArray(); Arrays.sort(sorted);
        byte[] bs = new byte[300]; new Random(6).nextBytes(bs); Arrays.sort(bs);
        p("sort", Arrays.hashCode(sorted) + " " + Arrays.hashCode(bs) + " " + Arrays.binarySearch(sorted, sorted[77])
            + " " + Arrays.mismatch(sorted, sorted.clone()) + " " + Arrays.compare(bs, new byte[] {-128}));
    }

    /** Survivors of many collections keep their contents. */
    static void collected() {
        byte[][] keep = new byte[512][]; Object[] mixed = new Object[512];
        long check = 0;
        for (int k = 0; k < 60_000; k++) {
            int n = k % 97; byte[] b = new byte[n]; Arrays.fill(b, (byte) k);
            keep[k & 511] = b;
            mixed[(k * 7) & 511] = switch (k & 3) { case 0 -> new short[] {(short) k, 1, 2}; case 1 -> new int[] {k};
                case 2 -> new Object[] {b, "k" + k}; default -> new char[] {(char) k}; };
        }
        for (int k = 60_000 - 512; k < 60_000; k++) for (byte v : keep[k & 511]) check = check * 31 + (v == (byte) k ? 1 : 1000003);
        for (Object o : mixed) check = check * 31 + switch (o) { case short[] s -> s[0] + s[2]; case int[] i -> i[0];
            case Object[] a -> ((byte[]) a[0]).length + ((String) a[1]).length(); case char[] c -> c[0]; default -> -1; };
        p("gc", check);
    }

    static void run() throws Exception {
        bytecodes(); copies(); views(); handles(); unsafe(); text(); collected();
    }
    public static int test() throws Exception { out.setLength(0); run(); return out.toString().hashCode(); }
    public static void main(String[] a) throws Exception { run(); System.out.print(out); }
}
