/**
 * Verifies the JNA Option C contract: Native.load(name, libIface) throws
 * UnsatisfiedLinkError on jvmcraft instead of returning null / NPEing.
 *
 * Real JVM with working JNA: Native.load returns a non-null proxy bound to
 * the OS-loaded native library (e.g. /System/Library/Frameworks/IOKit.framework).
 *
 * jvmcraft (current): we don't run JNA's bundled `libjnidispatch.jnilib`, so
 * Native's internal calls produce nulls; downstream code (e.g. JNA's IOKit
 * interface holding `static INSTANCE = Native.load(...)`) NPEs in <clinit>,
 * cascading into anything that touches IOKit.
 *
 * Option C: intercept Native.load to throw UnsatisfiedLinkError. Java code that
 * uses JNA-backed libraries can then catch UnsatisfiedLinkError (or its
 * supertype LinkageError) and degrade gracefully — that's the standard
 * recovery pattern for missing native deps.
 */
public class TestJnaLoadFails {

    /** Marker interface so we can call Native.load with a Library subtype. */
    public interface DummyLib extends com.sun.jna.Library {
        int someNativeFn(int a);
    }

    /**
     * Returns:
     *   1 — Native.load threw UnsatisfiedLinkError (Option C goal).
     *   2 — Native.load returned non-null (real JVM behavior — won't happen on jvmcraft).
     *   3 — Native.load threw something else (NPE / InternalError / etc. — current bug).
     */
    public static int testLoadThrowsUnsatisfiedLinkError() {
        try {
            DummyLib lib = com.sun.jna.Native.load("definitely_not_a_real_library_xxx", DummyLib.class);
            return (lib == null) ? 3 : 2;
        } catch (UnsatisfiedLinkError ule) {
            return 1;
        } catch (Throwable t) {
            return 3;
        }
    }

    /**
     * Verifies that user code using the standard "wrap JNA call, catch
     * UnsatisfiedLinkError, degrade gracefully" pattern works on jvmcraft.
     * This is what oshi / log4j / similar do for optional native features.
     *
     * Returns:
     *   1 — caught UnsatisfiedLinkError, fallback executed (correct).
     *   2 — Native.load succeeded (won't happen on jvmcraft).
     *   3 — caught a different Throwable (the bug).
     */
    public static int testCatchAndFallback() {
        DummyLib lib = null;
        try {
            lib = com.sun.jna.Native.load("definitely_not_a_real_library_xxx", DummyLib.class);
        } catch (UnsatisfiedLinkError ule) {
            // user-code fallback path
            return 1;
        } catch (Throwable t) {
            return 3;
        }
        return (lib != null) ? 2 : 3;
    }
}
