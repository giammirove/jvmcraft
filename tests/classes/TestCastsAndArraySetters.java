// The messages of failed casts, and java.lang.reflect.Array with every pair of types.
import java.lang.reflect.*; import java.util.*;
class TestCastsAndArraySetters {
  interface Run { void run() throws Throwable; }
  static void t(Run r) { try { r.run(); System.out.println("ok"); } catch (Throwable x) { System.out.println(x); } }
  static Object id(Object o) { return o; }
  public static void main(String[] args) {
    t(() -> { String s = (String) id(1); }); t(() -> { Integer s = (Integer) id(new TestCastsAndArraySetters()); }); t(() -> { TestCastsAndArraySetters s = (TestCastsAndArraySetters) id("a"); });
    t(() -> { Run s = (Run) id(new TestCastsAndArraySetters()); }); t(() -> { int[] s = (int[]) id(new long[0]); }); t(() -> { String[] s = (String[]) id(new Object[0]); });
    t(() -> { TestCastsAndArraySetters[] s = (TestCastsAndArraySetters[]) id(new int[0][0]); }); t(() -> { List<String> l = (List) List.of(1); String s = l.get(0); }); t(() -> { java.sql.Date d = (java.sql.Date) id(new Date()); });
    t(() -> { Runnable d = (Runnable) id(new int[0]); }); t(() -> { Object[] d = (Object[]) id(new int[0]); }); t(() -> { Object[] d = (Object[]) id(new int[0][]); });
    Object[] arrays = { new boolean[1], new byte[1], new char[1], new short[1], new int[1], new long[1], new float[1], new double[1], new Integer[1], new Object[1], "x", null };
    Object[] values = { true, (byte) 1, 'c', (short) 2, 3, 4L, 5f, 6d, "s", null };
    for (Object a : arrays) {
      String n = a == null ? "null" : a.getClass().getSimpleName();
      for (Object v : values) { System.out.print(n + " " + v + " "); t(() -> { Array.set(a, 0, v); System.out.print(Array.get(a, 0) + " "); }); }
      t(() -> Array.setBoolean(a, 0, true)); t(() -> Array.setByte(a, 0, (byte) 1)); t(() -> Array.setChar(a, 0, 'c')); t(() -> Array.setShort(a, 0, (short) 1)); t(() -> Array.setInt(a, 0, 1));
      t(() -> Array.setLong(a, 0, 1)); t(() -> Array.setFloat(a, 0, 1)); t(() -> Array.setDouble(a, 0, 1)); t(() -> Array.setInt(a, 1, 1)); t(() -> Array.set(a, -1, 1)); t(() -> Array.set(a, 5, "s"));
      t(() -> System.out.print(Array.getInt(a, 0) + " ")); t(() -> System.out.print(Array.getDouble(a, 0) + " ")); t(() -> Array.get(a, 1));
    }
    for (int i = 0; i < 4000; i++) { Object o = i % 1000 == 999 ? "x" : (Object) i; try { Integer k = (Integer) id(o); } catch (ClassCastException x) { System.out.println(x.getMessage()); } }
  }
}
