public class TestSlotDeep {

  Object stored;
  long storedLong;

  public TestSlotDeep() {}

  public TestSlotDeep(Object val) {
    this.stored = val;
  }

  // === Pattern: new Wrapper(factory()) — the DataOutputStream pattern ===
  // The caller does: new Wrapper(getObj()), Wrapper stores it in a field.
  // Then we read it back and verify non-null.

  static Object makeObject() {
    return new TestSlotDeep();
  }

  static TestSlotDeep wrapObject() {
    Object inner = makeObject();
    TestSlotDeep wrapper = new TestSlotDeep(inner);
    return wrapper;
  }

  public static int testWrapFactory() {
    TestSlotDeep w = wrapObject();
    if (w.stored == null) return -1;  // BUG: field is null
    return 1;  // OK
  }

  // === Pattern: chain of constructors (FilterOutputStream → super(out)) ===

  static class Base {
    Object out;
    Base(Object out) {
      this.out = out;
    }
  }

  static class Child extends Base {
    Child(Object out) {
      super(out);  // stores in parent's field
    }
  }

  public static int testInheritedFieldStore() {
    Object payload = new TestSlotDeep();
    Child c = new Child(payload);
    if (c.out == null) return -1;  // BUG
    if (c.out != payload) return -2;  // wrong ref
    return 1;
  }

  // === Pattern: method returns object, caller passes it to constructor ===

  static Object createPayload() {
    return new TestSlotDeep();
  }

  public static int testPassReturnToConstructor() {
    Object payload = createPayload();
    TestSlotDeep wrapper = new TestSlotDeep(payload);
    if (wrapper.stored == null) return -1;
    if (wrapper.stored != payload) return -2;
    return 1;
  }

  // === Pattern: multiple frames deep ===
  // A calls B calls C, C creates object, returns to B, B returns to A,
  // A stores in field and reads back.

  static Object deepCreate() {
    return innerCreate();
  }

  static Object innerCreate() {
    return new TestSlotDeep();
  }

  public static int testDeepReturnChain() {
    Object obj = deepCreate();
    if (obj == null) return -1;
    TestSlotDeep wrapper = new TestSlotDeep(obj);
    if (wrapper.stored == null) return -2;
    if (wrapper.stored != obj) return -3;
    return 1;
  }

  // === Pattern: Long flows through multiple method calls (StringConcat style) ===

  static long step1(long coder) {
    return coder + 5;
  }

  static long step2(long coder) {
    return step1(coder) + 3;
  }

  static long step3(long coder) {
    return step2(coder) + 2;
  }

  public static long testLongChain() {
    long result = step3(0);
    return result;  // should be 10
  }

  // === Pattern: Long and Object interleaved on stack ===
  // Simulates StringConcatHelper.prepend(long, byte[], String)

  static long fakePrepend(long coder, Object buf, Object str) {
    if (buf == null) return -1;
    if (str == null) return -2;
    return coder + 8;  // "prepend" adds 8 to coder
  }

  public static long testLongObjectInterleaved() {
    Object buf = new TestSlotDeep();
    Object str = new TestSlotDeep();
    long coder = 0;
    coder = fakePrepend(coder, buf, str);
    coder = fakePrepend(coder, buf, str);
    return coder;  // should be 16
  }

  // === Pattern: dup before invokespecial (the new X(arg) idiom) ===
  // bytecode: new, dup, <push arg>, invokespecial <init>, astore

  public static int testDupBeforeInit() {
    // This compiles to: new TestSlotDeep, dup, aload<payload>, invokespecial <init>(Object)
    Object payload = new TestSlotDeep();
    TestSlotDeep obj = new TestSlotDeep(payload);
    if (obj == null) return -1;
    if (obj.stored == null) return -2;
    if (obj.stored != payload) return -3;
    return 1;
  }

  // === Pattern: Long stored and loaded from field ===

  public static long testLongFieldRoundtrip() {
    TestSlotDeep obj = new TestSlotDeep();
    obj.storedLong = 0xCAFE_BABE_DEAD_BEEFL;
    long read = obj.storedLong;
    if (read != 0xCAFE_BABE_DEAD_BEEFL) return -1;
    return read;
  }

  // === Pattern: Object array element store and load ===

  public static int testObjectArrayRoundtrip() {
    Object[] arr = new Object[3];
    Object o1 = new TestSlotDeep();
    Object o2 = new TestSlotDeep();
    arr[0] = o1;
    arr[1] = o2;
    arr[2] = o1;
    if (arr[0] != o1) return -1;
    if (arr[1] != o2) return -2;
    if (arr[2] != o1) return -3;
    if (arr[0] == arr[1]) return -4;  // should be different objects
    return 1;
  }

  // === Pattern: Object passed as arg to invokevirtual, returned ===

  Object identity() {
    return this;
  }

  public static int testVirtualReturnSelf() {
    TestSlotDeep obj = new TestSlotDeep();
    Object returned = obj.identity();
    if (returned == null) return -1;
    if (returned != obj) return -2;
    return 1;
  }
}
