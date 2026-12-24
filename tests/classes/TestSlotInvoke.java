public class TestSlotInvoke {

  Object field;

  public TestSlotInvoke() {}

  public Object getField() {
    return this.field;
  }

  public void setField(Object val) {
    this.field = val;
  }

  // This method does invokevirtual internally (not through call_and_resolve_method)
  // The bytecode will be: aload_0, invokevirtual getField, astore_1, aload_1, areturn
  public static int testInvokeVirtualReturn() {
    TestSlotInvoke obj = new TestSlotInvoke();
    obj.field = new TestSlotInvoke();  // store non-null
    Object result = obj.getField();     // invokevirtual → areturn
    if (result == null) return -1;      // BUG: return lost
    if (result != obj.field) return -2; // BUG: wrong ref
    return 1;
  }

  // Pattern: invokevirtual returns non-null, caller passes to constructor
  // This is EXACTLY: new DataOutputStream(s.getOutputStream())
  public static int testReturnPassedToConstructor() {
    TestSlotInvoke source = new TestSlotInvoke();
    source.field = new TestSlotInvoke();       // "the OutputStream"
    Object gotten = source.getField();          // invokevirtual getField → areturn
    TestSlotInvoke wrapper = new TestSlotInvoke();
    wrapper.setField(gotten);                   // invokevirtual setField
    Object readBack = wrapper.getField();       // invokevirtual getField
    if (readBack == null) return -1;
    if (readBack != source.field) return -2;
    return 1;
  }

  // Even more direct: inline the new+init+invoke pattern
  public static int testNewWrapInvoke() {
    TestSlotInvoke source = new TestSlotInvoke();
    source.field = new TestSlotInvoke();
    // This is the critical pattern:
    // new TestSlotInvoke, dup, invokespecial <init>, (stack: wrapper_ref)
    // aload source, invokevirtual getField (stack: wrapper_ref, result)
    // invokevirtual setField (consumes wrapper_ref + result)
    TestSlotInvoke wrapper = new TestSlotInvoke();
    wrapper.setField(source.getField());
    if (wrapper.field == null) return -1;
    if (wrapper.field != source.field) return -2;
    return 1;
  }

  // Pattern: Long return from invokevirtual used by caller
  long longVal;

  public long getLong() {
    return this.longVal;
  }

  public static long testLongVirtualReturn() {
    TestSlotInvoke obj = new TestSlotInvoke();
    obj.longVal = 0x1234_5678_ABCD_EF00L;
    long result = obj.getLong();  // invokevirtual → lreturn
    return result;
  }

  // Pattern: mix of invokevirtual on same object
  public static int testMultipleVirtualCalls() {
    TestSlotInvoke obj = new TestSlotInvoke();
    Object a = new TestSlotInvoke();
    Object b = new TestSlotInvoke();
    obj.setField(a);
    Object r1 = obj.getField();
    obj.setField(b);
    Object r2 = obj.getField();
    if (r1 == null) return -1;
    if (r2 == null) return -2;
    if (r1 == r2) return -3;      // should be different
    if (r1 != a) return -4;
    if (r2 != b) return -5;
    return 1;
  }

  // Pattern: interface-like dispatch (through abstract method)
  static Object indirectReturn(TestSlotInvoke src) {
    return src.getField();
  }

  public static int testIndirectReturn() {
    TestSlotInvoke obj = new TestSlotInvoke();
    obj.field = new TestSlotInvoke();
    Object result = indirectReturn(obj);
    if (result == null) return -1;
    if (result != obj.field) return -2;
    return 1;
  }
}
