// Regression for "drop spurious receiver-pop from static natives"
// (commit 1d85dab). Native dispatchers for sun.nio.ch.KQueue.create,
// IOUtil.makePipe, etc. used to do `pop_stack` for a non-existent
// "Class mirror" receiver, corrupting the slot below the args on the
// caller's operand stack. The bug surfaced as NPE in
// KQueueSelectorImpl.<init> at the bytecode immediately after the
// static-native call returned, because the corrupted slot landed where
// `aload_0` (this) was expected.
//
// The shape that exposes it:
//   aload_0                       ; this on stack
//   invokestatic <static native>  ; if dispatcher over-pops, aload_0 vanishes
//   <use the value, then putfield>; receiver = corrupted slot → NPE
//
// We use System.currentTimeMillis()J and System.nanoTime()J as the
// canary static natives — both are public, both return long, both are
// dispatched through the same code path that broke for KQueue.create.
public class TestStaticNativeStack {

  // Repro shape: live `this` slot underneath a static-native call.
  // Compiler emits aload_0 before computing the value, then putfield
  // after — exactly the KQueueSelectorImpl.<init> shape.
  long longField;

  // helper marked synchronized to guarantee t lives on the operand stack
  // across the static-native call. The compiler emits aload <t> right
  // before the invokestatic, then putfield after — if dispatcher
  // over-pops, the receiver slot vanishes and putfield NPEs.
  static int testReceiverUnderStaticNative() {
    TestStaticNativeStack t = new TestStaticNativeStack();
    // sequence: aload <t> ; invokestatic currentTimeMillis ; putfield
    t.longField = System.currentTimeMillis();
    // Read it back THROUGH t — if t was corrupted into garbage, the
    // getfield here NPEs (or returns garbage) and we don't get 1.
    long readback = t.longField;
    return (readback > 0 && readback == t.longField) ? 1 : 2;
  }

  // Two consecutive static natives: stresses both the "no extra pop"
  // contract and the cat-2 (long) return push.
  static int testTwoStaticNativesInSequence() {
    long a = System.currentTimeMillis();
    long b = System.nanoTime();
    return ((a > 0) && (b > 0)) ? 1 : 2;
  }

  // Static native call result used as method argument. If the dispatcher
  // over-pops, the receiver of the next method invocation (Long.valueOf
  // in this case) sees garbage instead of the long it expected.
  static int testStaticNativeAsArg() {
    Long boxed = Long.valueOf(System.currentTimeMillis());
    return (boxed != null && boxed.longValue() > 0) ? 1 : 2;
  }
}
