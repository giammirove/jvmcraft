import java.lang.foreign.*;
import java.lang.invoke.*;
import java.util.Arrays;
import static java.lang.foreign.ValueLayout.*;

/** java.lang.foreign: C functions, and Java methods that C calls. */
public class ForeignTest {
    static final Linker LINKER = Linker.nativeLinker();
    static final MethodHandles.Lookup LOOKUP = MethodHandles.lookup();
    static final StructLayout PAIR = MemoryLayout.structLayout(JAVA_LONG, JAVA_DOUBLE);
    static final StructLayout BIG = MemoryLayout.structLayout(JAVA_LONG, JAVA_LONG, JAVA_LONG);

    static MethodHandle c(String name, FunctionDescriptor type, Linker.Option... options) {
        return LINKER.downcallHandle(LINKER.defaultLookup().findOrThrow(name), type, options);
    }
    static MemorySegment stub(String name, FunctionDescriptor type, Arena arena) throws Exception {
        return LINKER.upcallStub(LOOKUP.findStatic(ForeignTest.class, name, type.toMethodType()), type, arena);
    }

    static int compare(MemorySegment a, MemorySegment b) { System.gc(); return Integer.compare(a.get(JAVA_INT, 0), b.get(JAVA_INT, 0)); }
    static double many(int a, long b, float c, double d, byte e, short f, int g, long h, int i, float j, double k, double l, double m, double n, double o, double p, double q, long r) {
        return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i + 10 * j + 11 * k + 12 * l + 13 * m + 14 * n + 15 * o + 16 * p + 17 * q + 18 * r;
    }
    static MemorySegment swap(MemorySegment pair) {
        MemorySegment result = Arena.ofAuto().allocate(PAIR);
        result.set(JAVA_LONG, 0, (long) pair.get(JAVA_DOUBLE, 8));
        result.set(JAVA_DOUBLE, 8, pair.get(JAVA_LONG, 0));
        return result;
    }
    static MemorySegment big(MemorySegment in, int add) {
        MemorySegment result = Arena.ofAuto().allocate(BIG);
        for (int i = 0; i < 3; i++) result.setAtIndex(JAVA_LONG, i, in.getAtIndex(JAVA_LONG, i) + add);
        return result;
    }
    static byte narrow(byte a, char b, boolean c) { System.out.println("narrow " + a + " " + (int) b + " " + c); return (byte) (a - 1); }

    public static void main(String[] args) throws Throwable {
        for (int round = 0; round < 3; round++) try (Arena arena = Arena.ofConfined()) {
            System.out.println((long) c("strlen", FunctionDescriptor.of(JAVA_LONG, ADDRESS)).invokeExact(arena.allocateFrom("hello")));

            MemorySegment array = arena.allocateFrom(JAVA_INT, 5, -3, 9, 0, 7, 1);
            var type = FunctionDescriptor.of(JAVA_INT, ADDRESS.withTargetLayout(JAVA_INT), ADDRESS.withTargetLayout(JAVA_INT));
            c("qsort", FunctionDescriptor.ofVoid(ADDRESS, JAVA_LONG, JAVA_LONG, ADDRESS)).invokeExact(array, 6L, 4L, stub("compare", type, arena));
            System.out.println(Arrays.toString(array.toArray(JAVA_INT)));

            type = FunctionDescriptor.of(JAVA_DOUBLE, JAVA_INT, JAVA_LONG, JAVA_FLOAT, JAVA_DOUBLE, JAVA_BYTE, JAVA_SHORT, JAVA_INT, JAVA_LONG, JAVA_INT, JAVA_FLOAT,
                JAVA_DOUBLE, JAVA_DOUBLE, JAVA_DOUBLE, JAVA_DOUBLE, JAVA_DOUBLE, JAVA_DOUBLE, JAVA_DOUBLE, JAVA_LONG);
            System.out.println((double) LINKER.downcallHandle(stub("many", type, arena), type)
                .invokeExact(1, -2L, 3.5f, 4.25, (byte) -5, (short) 6, 7, 1L << 33, 9, 10.5f, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18L));

            // In registers of both kinds, and in memory.
            MemorySegment pair = arena.allocate(PAIR);
            pair.set(JAVA_LONG, 0, 42);
            pair.set(JAVA_DOUBLE, 8, 7);
            type = FunctionDescriptor.of(PAIR, PAIR);
            MemorySegment swapped = (MemorySegment) LINKER.downcallHandle(stub("swap", type, arena), type).invokeExact((SegmentAllocator) arena, pair);
            System.out.println(swapped.get(JAVA_LONG, 0) + " " + swapped.get(JAVA_DOUBLE, 8));
            type = FunctionDescriptor.of(BIG, BIG, JAVA_INT);
            MemorySegment big = (MemorySegment) LINKER.downcallHandle(stub("big", type, arena), type).invokeExact((SegmentAllocator) arena, arena.allocateFrom(JAVA_LONG, 1, 2, 3), 10);
            System.out.println(Arrays.toString(big.toArray(JAVA_LONG)));
            type = FunctionDescriptor.of(JAVA_BYTE, JAVA_BYTE, JAVA_CHAR, JAVA_BOOLEAN);
            System.out.println((byte) LINKER.downcallHandle(stub("narrow", type, arena), type).invokeExact((byte) -128, (char) 65535, true));

            // Variadic, errno, and an array of the heap.
            MemorySegment text = arena.allocate(100);
            int length = (int) c("snprintf", FunctionDescriptor.of(JAVA_INT, ADDRESS, JAVA_LONG, ADDRESS, JAVA_INT, JAVA_DOUBLE), Linker.Option.firstVariadicArg(3))
                .invokeExact(text, 100L, arena.allocateFrom("%d and %.2f"), 12, 3.14159);
            System.out.println(length + " " + text.getString(0));
            MemorySegment state = arena.allocate(Linker.Option.captureStateLayout());
            int closed = (int) c("close", FunctionDescriptor.of(JAVA_INT, JAVA_INT), Linker.Option.captureCallState("errno")).invokeExact(state, -1);
            System.out.println(closed + " " + state.get(JAVA_INT, 0));
            byte[] bytes = "xheap\0".getBytes();
            System.out.println((long) c("strlen", FunctionDescriptor.of(JAVA_LONG, ADDRESS), Linker.Option.critical(true)).invokeExact(MemorySegment.ofArray(bytes).asSlice(1)));

            // A thread that C made.
            MemorySegment thread = arena.allocate(JAVA_LONG);
            type = FunctionDescriptor.of(ADDRESS, ADDRESS);
            int created = (int) c("pthread_create", FunctionDescriptor.of(JAVA_INT, ADDRESS, ADDRESS, ADDRESS, ADDRESS))
                .invokeExact(thread, MemorySegment.NULL, stub("run", type, arena), MemorySegment.ofAddress(5));
            int joined = (int) c("pthread_join", FunctionDescriptor.of(JAVA_INT, JAVA_LONG, ADDRESS)).invokeExact(thread.get(JAVA_LONG, 0), text);
            System.out.println(created + " " + joined + " " + text.get(JAVA_LONG, 0));
        }
    }
    static MemorySegment run(MemorySegment argument) {
        System.out.println("on a daemon thread: " + Thread.currentThread().isDaemon());
        return MemorySegment.ofAddress(argument.address() + 1);
    }
}
