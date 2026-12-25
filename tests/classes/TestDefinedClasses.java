import java.io.IOException;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandleProxies;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.function.Consumer;

/** What classes are that Lookup and java.lang.invoke define. */
public class TestDefinedClasses {
    static class Defined { }

    private static byte[] bytesOf(Class<?> c) throws IOException {
        try (var in = c.getResourceAsStream(c.getName() + ".class")) { return in.readAllBytes(); }
    }

    private static String name(Class<?> c) { return c.getName().replaceAll("0x[0-9a-f]+", "ADDRESS"); }

    /** The file of the class that calls it has another name and package. */
    public static void testInjectedInvoker() {
        Consumer<String> load = System::load;
        try { load.accept("/nonexistent.so"); } catch (UnsatisfiedLinkError e) { System.out.println(e.getMessage()); }
    }

    public static void testModuleOfProxy() throws Throwable {
        MethodHandle print = MethodHandles.lookup().findStatic(TestDefinedClasses.class, "hello", MethodType.methodType(void.class));
        Runnable proxy = MethodHandleProxies.asInterfaceInstance(Runnable.class, print);
        proxy.run();
        Module module = proxy.getClass().getModule();
        System.out.println(module.isNamed() + " " + proxy.getClass().isHidden() + " " + module.isExported(proxy.getClass().getPackageName()));
    }

    static void hello() { System.out.println("hello"); }

    public static void testDefinedTwice() throws Throwable {
        System.out.println(name(new Defined().getClass()));
        try {
            MethodHandles.lookup().defineClass(bytesOf(Defined.class));
        } catch (LinkageError e) {
            System.out.println(e.getClass() + " " + e.getMessage().replaceAll("@[0-9a-f]+", "@HASH"));
        }
    }

    public static void testHiddenClass() throws Throwable {
        Class<?> hidden = MethodHandles.lookup().defineHiddenClass(bytesOf(Defined.class), true, MethodHandles.Lookup.ClassOption.NESTMATE).lookupClass();
        System.out.println(name(hidden) + " " + hidden.getNestHost() + " " + (hidden.getModule() == TestDefinedClasses.class.getModule()));
        try { System.out.println(hidden.getDeclaringClass()); } catch (LinkageError e) { System.out.println(name(e.getClass()) + " " + e.getMessage().replaceAll("0x[0-9a-f]+", "ADDRESS")); }
    }
}
