public class TestInteger {

  public static void pop_ioperand() {
  }

  public static void iload() {
    int local0 = 0;
    int local1 = 1;
    int local2 = 1;
    int local3 = 1;
    int local4 = 1;
    int sum = local0 + local1;
  }

  public static void istore() {
    int local0 = 0;
    int local1 = 1;
    int local2 = 1;
    int local3 = 1;
    int local4 = 1;
    int sum = local0 + local1;
  }

  public static void iconst() {
  }

  public static void iushr() {
  }

  public static void ishl() {
  }

  public static void ishr() {
  }

  public static void i2() {
  }

  public static void _if() {
    int local0 = 2;
    int local1 = 3;
    if (local0 == local1) {
      return;
    }
    int local3 = 4;
  }

  public static void arithmetic() {
    int local0 = 23;
    local0 += 2;
  }

  public static void ireturn() {
    int local0 = 23;
    local0 += 2;
  }

  // Drives Integer.toString(int) intrinsic for a spread of ints, including
  // edge cases (Integer.MIN_VALUE, MAX_VALUE, 0, negatives). Returns a
  // hash that's bit-identical to what HotSpot produces — any divergence
  // in digit emission breaks the comparison.
  public static int testIntegerToString() {
    int[] cases = new int[] { 0, 1, -1, 9, 10, -10, 99, 100, -100,
                              42, -42, 1000, -1000, 12345, -12345,
                              Integer.MAX_VALUE, Integer.MIN_VALUE };
    int hash = 0;
    for (int v : cases) {
      String s = Integer.toString(v);
      hash = hash * 31 + s.hashCode();
      // Round-trip: parsing must yield the original int.
      if (Integer.parseInt(s) != v) {
        return -1;
      }
    }
    return hash;
  }

  // Verify Integer.toString(int) creates a fresh String each call (matches
  // HotSpot semantics — distinct objects). Returns 1 if both `equals` (same
  // content) AND `!=` (different identity), 0 otherwise.
  public static int testIntegerToStringIdentity() {
    String a = Integer.toString(42);
    String b = Integer.toString(42);
    boolean equalContent = a.equals(b);
    boolean differentIdentity = (a != b);
    return (equalContent && differentIdentity) ? 1 : 0;
  }
}
