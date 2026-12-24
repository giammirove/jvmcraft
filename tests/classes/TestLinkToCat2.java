import java.lang.invoke.*;

/**
 * Exercise the DMH$Holder.invokeStatic -> linkToStatic path with cat-2
 * (long/double) arguments — the case where the holder-fast-path arg
 * representation (2 slots/cat-2) differs from the linkTo arg representation
 * (1 slot/cat-2). Guards the push_link_to_args -> exec_native_link_to path.
 */
public class TestLinkToCat2 {

    static long addL(long a, long b) { return a + b; }
    static double addD(double a, double b) { return a + b; }
    // mixed: long, int, double, ref -> exercises cat-2 interleaved with cat-1
    static long mix(long a, int b, double c, String s) {
        return a + b + (long) c + s.length();
    }
    static long oneLong(long a) { return a * 3; }

    public static int testStaticLong() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle mh = l.findStatic(TestLinkToCat2.class, "addL",
                MethodType.methodType(long.class, long.class, long.class));
            long r = (long) mh.invokeExact(1000000000000L, 2000000000000L);
            if (r != 3000000000000L) return -1;
            // repeat to hit the cached path
            for (int i = 0; i < 8; i++) {
                if ((long) mh.invokeExact((long) i, (long) i) != (long) (2 * i)) return -(10 + i);
            }
            return 1;
        } catch (Throwable t) { System.out.println("testStaticLong: " + t); return -99; }
    }

    public static int testStaticDouble() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle mh = l.findStatic(TestLinkToCat2.class, "addD",
                MethodType.methodType(double.class, double.class, double.class));
            double r = (double) mh.invokeExact(1.5, 2.25);
            if (r != 3.75) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testStaticDouble: " + t); return -99; }
    }

    public static int testStaticMixed() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle mh = l.findStatic(TestLinkToCat2.class, "mix",
                MethodType.methodType(long.class, long.class, int.class, double.class, String.class));
            long r = (long) mh.invokeExact(100L, 20, 3.0, "abcd"); // 100+20+3+4 = 127
            if (r != 127L) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testStaticMixed: " + t); return -99; }
    }

    public static int testOneLong() {
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle mh = l.findStatic(TestLinkToCat2.class, "oneLong",
                MethodType.methodType(long.class, long.class));
            long r = (long) mh.invokeExact(7L);
            if (r != 21L) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testOneLong: " + t); return -99; }
    }
}
