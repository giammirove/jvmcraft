public class TestSlot {

  // Fields for putfield/getfield tests
  long longField;
  double doubleField;
  Object objField;
  int intField;

  // Constructor that stores a long
  public TestSlot(long val) {
    this.longField = val;
  }

  // === Static methods that exercise specific bytecode patterns ===

  // Pattern: ldc2_w + lstore + lload + lreturn
  // Tests Long roundtrip through locals
  public static long longRoundtrip() {
    long x = 0x1234_5678_9ABC_DEF0L;
    return x;
  }

  // Pattern: i2l + ladd + lreturn
  // Tests int-to-long conversion and long arithmetic
  public static long intToLongAdd(int a, int b) {
    long la = (long) a;
    long lb = (long) b;
    return la + lb;
  }

  // Pattern: mixed int and long locals
  // Tests that long occupies 2 local slots and subsequent int is at correct index
  public static int mixedLocals(int a, long b, int c) {
    // locals: [a=0, b=1,2, c=3]
    return a + (int) b + c;
  }

  // Pattern: new + dup + invokespecial <init> + astore + getfield
  // Tests object creation with Long field, then reading it back
  public static long createAndRead() {
    TestSlot obj = new TestSlot(42L);
    return obj.longField;
  }

  // Pattern: putfield long + getfield long
  // Tests cat-2 field access
  public static long putGetLong() {
    TestSlot obj = new TestSlot(0L);
    obj.longField = 99999999999L;
    return obj.longField;
  }

  // Pattern: putfield double + getfield double
  public static double putGetDouble() {
    TestSlot obj = new TestSlot(0L);
    obj.doubleField = 3.14159;
    return obj.doubleField;
  }

  // Pattern: method that returns an Object used by caller
  // Tests that areturn value flows correctly to caller's stack
  public static Object returnObject() {
    TestSlot obj = new TestSlot(7L);
    return obj;
  }

  // Pattern: call a method that returns Object, then use the result
  // This is the pattern that fails in new DataOutputStream(s.getOutputStream())
  public static long callAndUseReturn() {
    Object obj = returnObject();
    TestSlot ts = (TestSlot) obj;
    return ts.longField;
  }

  // Pattern: multiple object allocations and field stores
  // Tests that putfield on different objects doesn't interfere
  public static long multipleObjects() {
    TestSlot a = new TestSlot(100L);
    TestSlot b = new TestSlot(200L);
    TestSlot c = new TestSlot(300L);
    return a.longField + b.longField + c.longField;
  }

  // Pattern: long comparison and branching
  public static int longCompare(long a, long b) {
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
  }

  // Pattern: double arithmetic
  public static double doubleArith(double a, double b) {
    return (a + b) * (a - b);
  }

  // Pattern: pass long through multiple method calls
  public static long passLongThrough(long val) {
    return addOne(val);
  }

  private static long addOne(long val) {
    return val + 1;
  }

  // Pattern: array of longs
  public static long longArray() {
    long[] arr = new long[3];
    arr[0] = 10L;
    arr[1] = 20L;
    arr[2] = 30L;
    return arr[0] + arr[1] + arr[2];
  }
}
