import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;

/**
 * Tests VarHandle compareAndSet with null — the exact pattern that broke
 * Socket.getOutputStream() after the Slot conversion.
 */
public class TestSlotVarHandle {

  volatile Object field;
  volatile Object field2;
  volatile long longField;

  private static final VarHandle FIELD;
  private static final VarHandle FIELD2;
  private static final VarHandle LONG_FIELD;

  static {
    try {
      MethodHandles.Lookup l = MethodHandles.lookup();
      FIELD = l.findVarHandle(TestSlotVarHandle.class, "field", Object.class);
      FIELD2 = l.findVarHandle(TestSlotVarHandle.class, "field2", Object.class);
      LONG_FIELD = l.findVarHandle(TestSlotVarHandle.class, "longField", long.class);
    } catch (Exception e) {
      throw new RuntimeException(e);
    }
  }

  // === CAS null → value (the Socket.getOutputStream pattern) ===
  public static int testCasNullToValue() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    Object payload = new Object();
    // field is null (default). CAS(null, payload) should succeed.
    boolean ok = FIELD.compareAndSet(obj, null, payload);
    if (!ok) return -1;          // CAS failed — THE BUG
    if (obj.field == null) return -2;  // field still null after CAS
    if (obj.field != payload) return -3;  // wrong value stored
    return 1;
  }

  // === CAS value → null ===
  public static int testCasValueToNull() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    Object payload = new Object();
    obj.field = payload;
    boolean ok = FIELD.compareAndSet(obj, payload, null);
    if (!ok) return -1;
    if (obj.field != null) return -2;
    return 1;
  }

  // === CAS fails when expected doesn't match ===
  public static int testCasFails() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    Object a = new Object();
    Object b = new Object();
    obj.field = a;
    boolean ok = FIELD.compareAndSet(obj, b, new Object()); // b != a, should fail
    if (ok) return -1;  // should NOT succeed
    if (obj.field != a) return -2;  // field should be unchanged
    return 1;
  }

  // === CAS on long field ===
  public static int testCasLong() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    obj.longField = 42L;
    boolean ok = LONG_FIELD.compareAndSet(obj, 42L, 99L);
    if (!ok) return -1;
    if (obj.longField != 99L) return -2;
    return 1;
  }

  // === Lazy init pattern (exactly Socket.getOutputStream) ===
  public static int testLazyInit() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    // Simulate: if (field == null) { field = CAS(null, new); }
    Object out = obj.field;
    if (out == null) {
      out = new Object();
      if (!FIELD.compareAndSet(obj, null, out)) {
        out = (Object) obj.field;  // another thread set it
      }
    }
    if (out == null) return -1;
    if (obj.field == null) return -2;
    if (obj.field != out) return -3;
    return 1;
  }

  // === Two independent CAS on different fields ===
  public static int testTwoFields() {
    TestSlotVarHandle obj = new TestSlotVarHandle();
    Object a = new Object();
    Object b = new Object();
    boolean ok1 = FIELD.compareAndSet(obj, null, a);
    boolean ok2 = FIELD2.compareAndSet(obj, null, b);
    if (!ok1) return -1;
    if (!ok2) return -2;
    if (obj.field != a) return -3;
    if (obj.field2 != b) return -4;
    return 1;
  }

  public static void main(String[] args) {
    System.out.println("testCasNullToValue: " + testCasNullToValue());
    System.out.println("testCasValueToNull: " + testCasValueToNull());
    System.out.println("testCasFails: " + testCasFails());
    System.out.println("testCasLong: " + testCasLong());
    System.out.println("testLazyInit: " + testLazyInit());
    System.out.println("testTwoFields: " + testTwoFields());
  }
}
