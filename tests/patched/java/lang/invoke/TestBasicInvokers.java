package java.lang.invoke;

/** Calls through the handles of MethodHandle.invokeBasic, which have a method of the VM. */
public class TestBasicInvokers {
    static int add(int a, int b) { return a + b; }
    static long mix(long a, String s, double d, byte b) { return a * 31 + s.length() + (long) d + b; }
    static Object pick(Object a, Object b) { return a == null ? b : a; }
    static void count(int n) { counter += n; }
    static int counter;

    static MethodHandle basicInvoker(MethodType type) { return type.basicType().invokers().basicInvoker(); }

    public static void main(String[] args) throws Throwable {
        MethodHandles.Lookup l = MethodHandles.lookup();
        Class<?> c = TestBasicInvokers.class;
        MethodHandle add = l.findStatic(c, "add", MethodType.methodType(int.class, int.class, int.class));
        MethodHandle mix = l.findStatic(c, "mix", MethodType.methodType(long.class, long.class, String.class, double.class, byte.class));
        MethodHandle pick = l.findStatic(c, "pick", MethodType.methodType(Object.class, Object.class, Object.class));
        MethodHandle count = l.findStatic(c, "count", MethodType.methodType(void.class, int.class));
        MethodHandle addInvoker = basicInvoker(add.type()), mixInvoker = basicInvoker(mix.type());
        MethodHandle pickInvoker = basicInvoker(pick.type()), countInvoker = basicInvoker(count.type());
        for (MethodHandle i : new MethodHandle[] { addInvoker, mixInvoker, pickInvoker, countInvoker }) {
            MemberName m = i.internalMemberName();
            System.out.println(i.type() + " " + m.getName() + " kind " + m.getReferenceKind() + " " + m.getMethodType()
                    + " static " + m.isStatic() + " final " + m.isFinal() + " native " + m.isNative());
        }
        long sum = 0;
        for (int i = 0; i < 30000; i++) {
            sum += (int) addInvoker.invokeExact(add, i, 3);
            sum += (long) mixInvoker.invokeExact(mix, (long) i, (Object) "four", 2.5, 7);
            sum += ((String) (Object) pickInvoker.invokeExact(pick, (Object) null, (Object) "abc")).length();
            countInvoker.invokeExact(count, i & 3);
        }
        System.out.println(sum + " " + counter);
        System.out.println(addInvoker.invokeWithArguments(add, 4, 5));
        try {
            Object o = (int) addInvoker.invokeExact((MethodHandle) null, 1, 2);
            System.out.println("no exception " + o);
        } catch (NullPointerException e) {
            System.out.println("NullPointerException");
        }
    }
}
