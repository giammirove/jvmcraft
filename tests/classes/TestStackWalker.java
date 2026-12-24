import java.lang.StackWalker.Option;
import java.lang.StackWalker.StackFrame;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.function.Supplier;

/** java.lang.StackWalker: what it tells about frames, walks of several batches, and what it leaves out. */
public class TestStackWalker {
    static final StringBuilder out = new StringBuilder();
    static final StackWalker PLAIN = StackWalker.getInstance();
    static final StackWalker CLASSES = StackWalker.getInstance(Option.RETAIN_CLASS_REFERENCE);
    static final StackWalker HIDDEN = StackWalker.getInstance(Set.of(Option.RETAIN_CLASS_REFERENCE, Option.SHOW_HIDDEN_FRAMES));
    static final StackWalker NO_METHODS = StackWalker.getInstance(Set.of(Option.RETAIN_CLASS_REFERENCE, Option.DROP_METHOD_INFO));

    /** Only the frames of this class: who calls it differs. */
    static boolean ours(StackFrame f) { return f.getClassName().startsWith("TestStackWalker"); }

    static void show(String what, StackFrame f) {
        out.append(what).append(' ').append(f.getClassName()).append('.').append(f.getMethodName()).append(f.getMethodType()).append(' ').append(f.getDescriptor())
            .append(" bci ").append(f.getByteCodeIndex()).append(" line ").append(f.getLineNumber()).append(" file ").append(f.getFileName())
            .append(f.isNativeMethod() ? " native " : " ").append(f.getDeclaringClass().getSimpleName()).append(' ').append(f.toStackTraceElement()).append('\n');
    }

    static class Maker {
        final List<StackFrame> frames;
        Maker(int a, String b) { frames = CLASSES.walk(s -> s.filter(TestStackWalker::ours).toList()); }
    }

    static int deep(int n, Supplier<Integer> last) { return n == 0 ? last.get() : deep(n - 1, last) + 1; }

    static Class<?> caller() { return CLASSES.getCallerClass(); }
    static class Other { static Class<?> ask() { return caller(); } }

    public static int run() throws Throwable {
        out.setLength(0);
        for (StackFrame f : new Maker(1, "x").frames) if (!f.getMethodName().equals("main")) show("made", f);
        out.append("caller ").append(caller().getName()).append(' ').append(Other.ask().getName()).append('\n');

        // More frames than a batch has.
        for (int depth : new int[] {0, 5, 6, 7, 8, 9, 31, 32, 33, 100, 700}) {
            out.append("deep ").append(deep(depth, () -> PLAIN.walk(s -> (int) s.filter(f -> f.getMethodName().equals("deep")).count())))
                .append(' ').append(deep(depth, () -> NO_METHODS.walk(s -> (int) s.filter(f -> f.getDeclaringClass() == TestStackWalker.class).count())) > depth)
                .append(' ').append(deep(depth, () -> PLAIN.walk(s -> s.filter(f -> !f.getMethodName().equals("main")).filter(TestStackWalker::ours).skip(1).limit(2).mapToInt(StackFrame::getLineNumber).sum()))).append('\n');
        }

        // A walk inside another, which goes on afterwards.
        out.append("nested ").append(deep(40, () -> PLAIN.walk(s -> (int) s.filter(TestStackWalker::ours).filter(f ->
            PLAIN.walk(t -> t.filter(TestStackWalker::ours).count()) > 40 && f.getMethodName().equals("deep")).count()))).append('\n');

        // Through reflection and a method handle, whose own frames are hidden.
        var m = TestStackWalker.class.getDeclaredMethod("names", StackWalker.class);
        out.append("reflection ").append(m.invoke(null, CLASSES)).append('\n');
        var h = MethodHandles.lookup().findStatic(TestStackWalker.class, "names", MethodType.methodType(String.class, StackWalker.class));
        out.append("handle ").append((String) h.invokeExact(CLASSES)).append('\n');
        Set<String> all = new HashSet<>(List.of(names(HIDDEN).split(" ")));
        out.append("hidden ").append(all.contains("names")).append('\n');

        for (int i = 0; i < 2; i++) {
            try {
                if (i == 0) PLAIN.walk(s -> s).count(); else PLAIN.walk(s -> { throw new IllegalArgumentException("mine"); });
            } catch (IllegalStateException | IllegalArgumentException e) { out.append(e.getClass().getSimpleName()).append(' ').append(e.getMessage()).append('\n'); }
        }
        try { PLAIN.getCallerClass(); } catch (UnsupportedOperationException e) { out.append(e.getMessage()).append('\n'); }
        try { NO_METHODS.walk(s -> s.findFirst().get().getMethodName()); } catch (UnsupportedOperationException e) { out.append("no name\n"); }
        try { PLAIN.walk(s -> s.findFirst().get().getMethodType()); } catch (UnsupportedOperationException e) { out.append("no type\n"); }
        return out.toString().hashCode();
    }
    static String names(StackWalker w) {
        return w.walk(s -> s.filter(TestStackWalker::ours).map(f -> f.getMethodName()).filter(n -> !n.matches("main|invoke.*|test.*")).limit(3).toList()).toString().replaceAll("[\\[\\],]", "");
    }

    public static void main(String[] args) throws Throwable {
        run();
        System.out.print(out);
        System.out.println(run());
    }
}
