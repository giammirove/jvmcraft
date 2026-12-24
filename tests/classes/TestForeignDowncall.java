import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;

public class TestForeignDowncall {
    public static void main(String[] args) throws Throwable {
        Linker linker = Linker.nativeLinker();
        SymbolLookup libc = linker.defaultLookup();

        MethodHandle getpid = linker.downcallHandle(
                FunctionDescriptor.of(ValueLayout.JAVA_INT));
        int pid = (int) getpid.invokeExact(libc.find("getpid").orElseThrow());
        if (pid <= 0) throw new AssertionError("getpid=" + pid);

        MethodHandle kill = linker.downcallHandle(FunctionDescriptor.of(
                ValueLayout.JAVA_INT, ValueLayout.JAVA_INT, ValueLayout.JAVA_INT));
        int alive = (int) kill.invokeExact(libc.find("kill").orElseThrow(), pid, 0);
        if (alive != 0) throw new AssertionError("kill(pid, 0)=" + alive);

        MethodHandle close = linker.downcallHandle(
                FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT),
                Linker.Option.captureCallState("errno"));
        MemorySegment state = Arena.ofAuto().allocate(Linker.Option.captureStateLayout());
        int closed = (int) close.invokeExact(libc.find("close").orElseThrow(), state, -1);
        if (closed != -1) throw new AssertionError("close(-1)=" + closed);

        MethodHandle memchr = linker.downcallHandle(FunctionDescriptor.of(
                ValueLayout.ADDRESS, ValueLayout.ADDRESS,
                ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG));
        MemorySegment errnoByte = (MemorySegment) memchr.invokeExact(
                libc.find("memchr").orElseThrow(), state, 9, 4L);
        if (errnoByte.address() != state.address()) {
            throw new AssertionError("errno capture did not write EBADF");
        }

        MemorySegment ceilSymbol = SymbolLookup.libraryLookup("libm.so.6", Arena.ofAuto())
                .find("ceil").orElseThrow();
        MethodHandle ceil = linker.downcallHandle(FunctionDescriptor.of(
                ValueLayout.JAVA_DOUBLE, ValueLayout.JAVA_DOUBLE));
        double rounded = (double) ceil.invokeExact(ceilSymbol, 1.25d);
        if (rounded != 2.0d) throw new AssertionError("ceil=" + rounded);

        System.out.println("foreign downcalls OK");
    }
}
