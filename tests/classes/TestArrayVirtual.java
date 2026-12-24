// One invokevirtual call site that sees both array and non-array receivers.
// An array klass has java.lang.Object's vtable (HotSpot Universe::base_vtable),
// so whichever receiver kind links the site first, the other kind must
// still select correctly through the same constant-pool cache entry.
public class TestArrayVirtual {
  static final class Point {
    final int x;
    Point(int x) { this.x = x; }
    @Override public int hashCode() { return 1000 + x; }
    @Override public String toString() { return "P" + x; }
    @Override public boolean equals(Object o) { return o instanceof Point p && p.x == x; }
  }

  // Each helper is a single call site per Object method.
  static Class<?> cls(Object o) { return o.getClass(); }
  static int hash(Object o) { return o.hashCode(); }
  static String str(Object o) { return o.toString(); }
  static boolean eq(Object a, Object b) { return a.equals(b); }

  static Class<?> cls2(Object o) { return o.getClass(); }
  static int hash2(Object o) { return o.hashCode(); }
  static String str2(Object o) { return o.toString(); }
  static boolean eq2(Object a, Object b) { return a.equals(b); }

  static boolean check(boolean arrayFirst) {
    int[] ia = {1, 2, 3};
    String[] sa = {"a"};
    Point p = new Point(7);
    String s = "hello";
    for (int i = 0; i < 3; i++) {
      if (arrayFirst) {
        if (cls(ia) != int[].class || cls(sa) != String[].class) return false;
        if (cls(p) != Point.class || cls(s) != String.class) return false;
        if (hash(ia) != System.identityHashCode(ia)) return false;
        if (hash(p) != 1007 || hash(s) != "hello".hashCode()) return false;
        if (!str(ia).startsWith("[I@") || !str(p).equals("P7") || !str(s).equals("hello")) return false;
        if (!eq(ia, ia) || eq(ia, new int[] {1, 2, 3})) return false;
        if (!eq(p, new Point(7)) || eq(p, new Point(8))) return false;
      } else {
        if (cls2(p) != Point.class || cls2(s) != String.class) return false;
        if (cls2(ia) != int[].class || cls2(sa) != String[].class) return false;
        if (hash2(p) != 1007 || hash2(s) != "hello".hashCode()) return false;
        if (hash2(ia) != System.identityHashCode(ia)) return false;
        if (!str2(p).equals("P7") || !str2(s).equals("hello") || !str2(sa).startsWith("[Ljava.lang.String;@")) return false;
        if (!eq2(p, new Point(7)) || eq2(p, new Point(8))) return false;
        if (!eq2(ia, ia) || eq2(ia, new int[] {1, 2, 3})) return false;
      }
    }
    return true;
  }

  public static int testArrayFirst() { return check(true) ? 1 : 0; }
  public static int testObjectFirst() { return check(false) ? 1 : 0; }

  // Array clone through an Object-typed call is not expressible (clone is
  // protected), so exercise int[].clone() at a site that also links
  // getClass on the clone result.
  public static int testCloneThenGetClass() {
    int[] a = {4, 5};
    for (int i = 0; i < 3; i++) {
      int[] b = a.clone();
      if (b == a || b[1] != 5 || cls(b) != int[].class) return 0;
    }
    return 1;
  }
}
