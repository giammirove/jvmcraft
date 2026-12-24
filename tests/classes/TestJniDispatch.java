/**
 * Verifies jvmcraft's JNI dispatch by exercising specific bridge surfaces
 * via a small native helper library (tests/native_jni_test/, built as a
 * cdylib that exposes Java_TestJniDispatch_* JNI functions).
 *
 * Why this matters: JNA's Native.open relies on the JNI bridge to call
 * back into the JVM through JNIEnv*. When the bridge produces wrong
 * results, JNA's loadLibrary chain NPEs deep inside its own code. These
 * tests isolate each part of the bridge so failures point at one
 * surface (arg marshalling vs JNIEnv callback vs FindClass vs ThrowNew)
 * instead of the whole opaque cascade.
 */
public class TestJniDispatch {

    /**
     * Whether the native helper lib has been loaded. We try a few candidate
     * paths relative to the project root (where `cargo test` is run): the
     * Makefile builds the cdylib into `tests/native_jni_test/target/release/`.
     * If load fails, test methods return -100 so the Rust driver can skip
     * gracefully (e.g. on platforms without the prebuilt artifact).
     */
    static boolean loaded = false;
    static {
        String[] candidates = {
            "tests/native_jni_test/target/release/libjvmcraft_jni_test.dylib",
            "tests/native_jni_test/target/release/libjvmcraft_jni_test.so",
            "tests/native_jni_test/target/release/jvmcraft_jni_test.dll",
        };
        for (String path : candidates) {
            try {
                System.load(new java.io.File(path).getAbsolutePath());
                loaded = true;
                break;
            } catch (Throwable t) {
                // try next candidate
            }
        }
    }

    private static native long nativeDoubleLong(long n);
    private static native int nativeStringLength(String s);
    private static native int nativeFindClassNonNull();
    private static native int nativeThrowIAE();
    /** Bound only via JNI_OnLoad's RegisterNatives — no exported
     * Java_TestJniDispatch_nativeRegisteredAdd symbol exists. */
    private static native int nativeRegisteredAdd(int a, int b);
    /** Probe for the call counter incremented by registered_add_int_int. */
    private static native int nativeRegisteredCallCount();
    /** Returns a fixed long (the "fake CFDictionary*"). */
    private static native long nativeMakePeer();
    /** Reads obj.peer via GetFieldID + GetLongField. */
    private static native long nativeReadPeer(Object obj);
    /** Iterates an Object[] of FakePointers, sums their peer fields. */
    private static native long nativeSumPeers(Object[] arr);
    /** malloc(8), store SENTINEL_DEREF, return the address as long. */
    private static native long nativeAllocSentinel();
    /** Read obj.peer, cast to *const i64, dereference, return value. */
    private static native long nativeDerefPeer(Object obj);
    /** Object[3] of FakePointers: native iterates, derefs args[1].peer,
     *  returns dereffed + args[0].peer + args[2].peer. */
    private static native long nativeChainedDeref(Object[] args);

    /**
     * Mimics com.sun.jna.Pointer for the chained-call test: a Java
     * object with a single `long peer` field, the same shape JNA uses
     * to thread native pointers between calls.
     */
    public static class FakePointer {
        public long peer;
        public FakePointer(long peer) { this.peer = peer; }
    }

    /** Returns 1 if 21*2 round-trips to 42, otherwise the wrong value. */
    public static long testDoubleLong() {
        if (!loaded) return -100;
        return nativeDoubleLong(21);
    }

    /** Returns the native function's int — see Rust source for codes. */
    public static int testStringLength() {
        if (!loaded) return -100;
        return nativeStringLength("hello");
    }

    /** Returns 1 if FindClass(java/lang/Long) returns non-null. */
    public static int testFindClass() {
        if (!loaded) return -100;
        return nativeFindClassNonNull();
    }

    /**
     * Returns:
     *   1 — IAE thrown by native, caught with expected message (correct).
     *   2 — native returned without throwing (ThrowNew didn't propagate).
     *   3 — caught a different Throwable (wrong type).
     *   4 — IAE caught but message wrong.
     *   -100 — native lib not loaded.
     */
    public static int testThrowFromNative() {
        if (!loaded) return -100;
        try {
            int r = nativeThrowIAE();
            return 2; // native returned without throw — bug
        } catch (IllegalArgumentException iae) {
            String msg = iae.getMessage();
            return ("boom from native".equals(msg)) ? 1 : 4;
        } catch (Throwable t) {
            return 3;
        }
    }

    /**
     * RegisterNatives end-to-end: nativeRegisteredAdd has NO
     * Java_TestJniDispatch_nativeRegisteredAdd symbol exported by the
     * cdylib. The only way this method resolves is via JNI_OnLoad
     * calling RegisterNatives at System.load time, and our JNI bridge
     * preferring the registered binding over dlsym.
     *
     * Returns:
     *   the sum (3 + 4 = 7) on success
     *   -100 if the native lib isn't loaded
     *   -101 if the call counter didn't increment (binding never reached)
     *   -102 if UnsatisfiedLinkError fired (RegisterNatives didn't bind)
     */
    public static int testRegisterNativesBinding() {
        if (!loaded) return -100;
        int countBefore = nativeRegisteredCallCount();
        int sum;
        try {
            sum = nativeRegisteredAdd(3, 4);
        } catch (UnsatisfiedLinkError ule) {
            return -102;
        }
        int countAfter = nativeRegisteredCallCount();
        if (countAfter != countBefore + 1) return -101;
        return sum;
    }

    /**
     * Chained native calls (JNA Pointer.peer round-trip).
     *   1. native A returns SENTINEL_PEER (a non-trivial long)
     *   2. wrap as FakePointer(peer=SENTINEL_PEER)
     *   3. native B reads back fp.peer via GetFieldID + GetLongField
     * Asserts the round-trip is bit-identical. If it isn't, JNA's
     * Pointer.peer threading between IOServiceMatching → IOService-
     * GetMatchingServices is broken — the suspected OSHI/IOKit failure.
     *
     * Returns the peer value on success (asserted in Rust), or
     *   -100 if the native lib isn't loaded.
     */
    public static long testChainedPointerRoundTrip() {
        if (!loaded) return -100L;
        long made = nativeMakePeer();          // step 1: get long from native
        FakePointer fp = new FakePointer(made); // step 2: wrap
        return nativeReadPeer(fp);             // step 3: read back via JNI
    }

    // ── Probes to bisect the chained-pointer failure ─────────────────
    //
    // The chained-pointer test reads back 0 instead of the sentinel.
    // These probes isolate which step of the long-round-trip drops the
    // value: the native long return, the Java field write/read, or
    // JNI's GetLongField. Each runs without triggering the others so
    // a failure points at one specific surface.

    /** A: Just return what native A returned. If this is wrong, the
     *  native long-return ABI is broken (but nativeDoubleLong works,
     *  so we expect this to pass). */
    public static long probeNativeReturnLong() {
        if (!loaded) return -100L;
        return nativeMakePeer();
    }

    /** B: Pure Java — write and read fp.peer with NO JNI involvement.
     *  If this is wrong, the long field putfield/getfield path itself
     *  is broken (independent of JNI). */
    public static long probePureJavaFieldRoundTrip() {
        FakePointer fp = new FakePointer(0xDEADBEEFCAFEBABEL);
        return fp.peer;
    }

    /** C: Like the failing chained test but with a literal — confirms
     *  nativeReadPeer alone (GetFieldID + GetLongField path), without
     *  involving the native return value. */
    public static long probeJniReadLiteralPeer() {
        if (!loaded) return -100L;
        FakePointer fp = new FakePointer(0xDEADBEEFCAFEBABEL);
        return nativeReadPeer(fp);
    }

    /**
     * Object[] marshaling — the path JNA uses for invoke args. Native
     * iterates an Object[] of three FakePointers via GetArrayLength +
     * GetObjectArrayElement + GetLongField, returns sum of peers.
     *
     * Sentinels chosen so a naive bug would be visible: 0xAA + 0xBB +
     * 0xCC = 0x231 (561). High bits are zero — keeps the test robust
     * even if there's a subtle sign-extension bug in our Object[]
     * element fetch path.
     *
     * Returns sum on success, -100 if native lib not loaded.
     */
    public static long testObjectArrayMarshaling() {
        if (!loaded) return -100L;
        Object[] arr = new Object[] {
            new FakePointer(0xAAL),
            new FakePointer(0xBBL),
            new FakePointer(0xCCL),
        };
        return nativeSumPeers(arr);
    }

    /**
     * Dereferenceable-pointer round-trip — the JNA OSHI pattern:
     *   1. native A allocates and returns a real C pointer (long)
     *   2. Java wraps as FakePointer(peer=long)
     *   3. native B reads peer, casts back to *const i64, dereferences
     *
     * If the long survives steps 1-3 bit-identical (verified by the
     * earlier chained test) but the dereference at step 3 SEGVs or
     * returns the wrong value, then the long *value* survived but the
     * *pointer it represents* didn't — e.g., we somewhere relocated
     * the value to a different range (heap-ref offset, sign-extended,
     * masked into a 32-bit space).
     *
     * Returns SENTINEL_DEREF on success, -100 if native lib not
     * loaded, -1..-4 for individual native B failures.
     */
    public static long testDereferenceableRoundTrip() {
        if (!loaded) return -100L;
        long addr = nativeAllocSentinel();          // step 1: alloc + write
        FakePointer fp = new FakePointer(addr);     // step 2: wrap
        return nativeDerefPeer(fp);                 // step 3: read back + deref
    }

    /**
     * Full JNA-shaped chained call — mimics
     * IOServiceGetMatchingServices(masterPort, matching, ref):
     *   1. native A allocates + returns the "matching CFDictionary*"
     *   2. Java wraps in a 3-element Object[] alongside other Pointers
     *   3. native B receives the args[], extracts each .peer via JNI,
     *      dereferences args[1].peer (the matching pointer)
     *
     * If args[1].peer points at the right memory after the round-trip
     * through Object[] marshaling, this passes. If JNA's flow only
     * fails when the pointer arrives via Object[] (vs as a direct arg),
     * this is the test that catches it.
     *
     * Returns dereffed_value + master_port + ref_peer on success.
     */
    public static long testFullChainedJnaShape() {
        if (!loaded) return -100L;
        long matchingAddr = nativeAllocSentinel();   // SENTINEL_DEREF stored at matchingAddr
        long masterPort = 0x4242L;                   // FULL_CHAIN_MASTER_PORT
        long refBuf = 0xCAFEL;                        // arbitrary non-zero ref
        Object[] args = new Object[] {
            new FakePointer(masterPort),
            new FakePointer(matchingAddr),           // step 1's result becomes step 2's arg
            new FakePointer(refBuf),
        };
        return nativeChainedDeref(args);
    }
}
