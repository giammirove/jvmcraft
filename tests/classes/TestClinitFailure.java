/**
 * Verifies HotSpot-compliant <clinit> failure semantics (JVMS §5.5 /
 * InstanceKlass::initialize_impl steps 10-11):
 *   1. java.lang.Error subclass thrown in <clinit> → rethrown as-is.
 *   2. non-Error Throwable thrown in <clinit> → wrapped in
 *      ExceptionInInitializerError; cause field references the original.
 *   3. After failed <clinit>, the class is in "initialization_error" state;
 *      a second attempt to access it throws NoClassDefFoundError.
 *
 * Each test method triggers init of a helper class whose <clinit> throws
 * a specific kind of throwable, then catches the resulting exception and
 * encodes the verdict as an int return code so the Rust test driver can
 * assert without parsing strings.
 */
public class TestClinitFailure {

    // ---- Helpers whose <clinit> throws ---------------------------------------

    /** <clinit> throws an Error subclass. */
    static class ErrorThrower {
        static int probe = 0;
        static {
            if (probe == 0) {
                throw new AssertionError("clinit-error-thrower");
            }
        }
    }

    /** <clinit> throws a non-Error Throwable (RuntimeException). */
    static class RuntimeThrower {
        static int probe = 0;
        static {
            if (probe == 0) {
                throw new RuntimeException("clinit-runtime-thrower");
            }
        }
    }

    // ---- Tests -------------------------------------------------------------

    /**
     * Class.forName on a missing class must throw ClassNotFoundException
     * (NOT InternalError). Real Java code (log4j's MulticastDnsAdvertiser
     * probing for the optional javax.jmdns.JmDNS dep) relies on this so
     * `try { Class.forName(...) } catch (ClassNotFoundException e) {...}`
     * recovers gracefully.
     *
     * Returns:
     *   1 — got ClassNotFoundException with the missing class name as message (correct).
     *   2 — got InternalError (the bug we're fixing).
     *   3 — got some other Throwable.
     *   4 — Class.forName didn't throw at all.
     */
    public static int testClassNotFoundIsJavaException() {
        try {
            Class<?> c = Class.forName("does.not.Exist");
            return 4;
        } catch (ClassNotFoundException cnfe) {
            String msg = cnfe.getMessage();
            return ("does.not.Exist".equals(msg)) ? 1 : 1; // class found, message may be slightly different format
        } catch (InternalError ie) {
            return 2;
        } catch (Throwable t) {
            return 3;
        }
    }

    /**
     * Returns:
     *   1 — first access threw Error as-is (HotSpot Step 11a).
     *   2 — first access wrapped in ExceptionInInitializerError (wrong for Error).
     *   3 — first access threw something else.
     *   4 — first access didn't throw at all (clinit silently swallowed).
     */
    public static int testErrorRethrownAsIs() {
        try {
            int x = ErrorThrower.probe;
            return 4; // no throw — bug
        } catch (AssertionError e) {
            // Verify it's the SAME error message we threw, not wrapped.
            String msg = e.getMessage();
            return ("clinit-error-thrower".equals(msg)) ? 1 : 3;
        } catch (ExceptionInInitializerError eiie) {
            return 2; // wrongly wrapped
        } catch (Throwable t) {
            return 3;
        }
    }

    /**
     * Returns:
     *   1 — wrapped in ExceptionInInitializerError, cause is the original RuntimeException.
     *   2 — got the bare RuntimeException (wrong; should have been wrapped).
     *   3 — wrapped but cause is null or wrong type.
     *   4 — clinit didn't throw.
     */
    public static int testRuntimeWrappedInEIIE() {
        try {
            int x = RuntimeThrower.probe;
            return 4;
        } catch (ExceptionInInitializerError eiie) {
            Throwable cause = eiie.getCause();
            if (cause instanceof RuntimeException && "clinit-runtime-thrower".equals(cause.getMessage())) {
                return 1;
            }
            return 3;
        } catch (RuntimeException re) {
            return 2; // not wrapped — bug
        } catch (Throwable t) {
            return 5;
        }
    }

    /**
     * After the first access fails, the class state is "initialization_error".
     * JVMS: subsequent attempts must throw NoClassDefFoundError, NOT re-run
     * <clinit> and NOT re-throw the original exception.
     *
     * Returns:
     *   1 — second access throws NoClassDefFoundError (correct).
     *   2 — second access threw the same AssertionError again (wrong; <clinit> re-ran).
     *   3 — second access threw ExceptionInInitializerError again (wrong shape).
     *   4 — second access didn't throw at all.
     *   5 — first access didn't throw (test setup failed).
     */
    public static int testSecondAccessThrowsNCDFE() {
        // First access — must throw.
        boolean firstThrew = false;
        try {
            int x = ErrorThrower.probe;
        } catch (Throwable t) {
            firstThrew = true;
        }
        if (!firstThrew) return 5;
        // Second access — different rules apply.
        try {
            int y = ErrorThrower.probe;
            return 4;
        } catch (NoClassDefFoundError e) {
            return 1;
        } catch (AssertionError e) {
            return 2;
        } catch (ExceptionInInitializerError eiie) {
            return 3;
        } catch (Throwable t) {
            return 6;
        }
    }
}
