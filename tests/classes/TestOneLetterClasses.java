// Classes that are called like the letter of a primitive type in a descriptor.
import java.lang.invoke.*; import java.lang.reflect.*; import java.util.*;
class I { int v = 7; static int s = 3; int get() { return v; } class J {} static I make(I i, int n, I[] a, int[] b) { return i; } }
class B extends I implements Z { public String z() { return "z"; } }
interface Z { String z(); }
class V { V[] of; I i; int n; static void run() {} }
class D { double d = 1.5; }
class S {} class C {} class F {}
class J { long j = 5; }
class TestOneLetterClasses {
  static void name(String n) { try { System.out.println(n + " -> " + Class.forName(n)); } catch (Throwable t) { System.out.println(n + " -> " + t); } }
  static void cast(Object o, Class<?> c) { try { System.out.println(c.cast(o).getClass()); } catch (ClassCastException e) { System.out.println("CCE " + e.getMessage()); } }
  public static void main(String[] args) throws Throwable {
    for (Class<?> c : new Class<?>[] { I.class, B.class, Z.class, V.class, D.class, S.class, C.class, F.class, J.class, I.J.class, int.class, void.class, long.class, I[].class, int[].class, Z[][].class, long[][].class })
      System.out.println(c + " " + c.getName() + " " + c.getSimpleName() + " " + c.isPrimitive() + " " + c.descriptorString() + " " + Modifier.toString(c.getModifiers()) + " " + c.getSuperclass() + " " + c.getComponentType() + " " + c.getEnclosingClass() + " " + Arrays.toString(c.getInterfaces()) + " [" + c.getPackageName() + "] " + (c.getClassLoader() != null) + " " + c.getModule().isNamed() + " " + (c == void.class ? "" : c.arrayType()));
    I i = new B(); Object o = new I[] { i, new I() }; Object p = new int[] { 1, 2 };
    System.out.println((o instanceof I[]) + " " + (o instanceof Object[]) + " " + (p instanceof int[]) + " " + (p instanceof Object[]) + " " + (o instanceof int[]) + " " + (p instanceof I[]) + " " + (i instanceof Z) + " " + (i instanceof B));
    System.out.println(((I[]) o)[0].get() + I.s + " " + ((int[]) p)[1] + " " + ((I[]) o).clone().length + " " + ((Z) i).z());
    Object[] store = new B[1]; try { store[0] = new I(); } catch (ArrayStoreException e) { System.out.println(e); }
    try { Object x = new I(); B b = (B) x; } catch (ClassCastException e) { System.out.println("CCE"); }
    cast(i, I.class); cast(o, I[].class); cast(p, int[].class);
    for (Class<?> c : new Class<?>[] { I.class, V.class, D.class, J.class, TestOneLetterClasses.class }) {
      Method[] ms = c.getDeclaredMethods(); Arrays.sort(ms, Comparator.comparing(Method::toString)); for (Method m : ms) System.out.println(m);
      for (Field f : c.getDeclaredFields()) System.out.println(f + " " + f.getType() + " " + f.getType().isPrimitive());
      System.out.println(Arrays.toString(c.getDeclaredConstructors()));
    }
    Object a = Array.newInstance(I.class, 2), b = Array.newInstance(int.class, 2), m = Array.newInstance(I.class, 2, 3), n = Array.newInstance(int.class, 2, 3), e = Array.newInstance(I[].class, 1);
    Array.set(a, 0, i); Array.set(b, 0, 5); Array.setInt(b, 1, 6); System.out.println(a.getClass() + " " + b.getClass() + " " + m.getClass() + " " + n.getClass() + " " + e.getClass() + " " + (Array.get(a, 0) == i) + " " + Array.get(b, 0) + Array.getInt(b, 1));
    try { Array.set(a, 0, 5); } catch (IllegalArgumentException x) { System.out.println(x); }
    try { Array.setInt(a, 0, 5); } catch (IllegalArgumentException x) { System.out.println(x); }
    try { Array.newInstance(void.class, 1); } catch (IllegalArgumentException x) { System.out.println(x); }
    I[][] multi = new I[2][3]; int[][] nums = new int[2][3]; System.out.println(multi.getClass() + " " + multi[1].getClass() + " " + nums[1].getClass() + " " + multi[1][1] + nums[1][1]);
    MethodHandles.Lookup l = MethodHandles.lookup(); MethodType t = MethodType.methodType(I.class, I.class, int.class, I[].class, int[].class);
    MethodHandle h = l.findStatic(I.class, "make", t); System.out.println(t + " " + t.toMethodDescriptorString() + " " + (((I) h.invokeExact(i, 1, (I[]) null, (int[]) null)) == i) + " " + h.type());
    System.out.println((int) l.findVarHandle(I.class, "v", int.class).get(i) + " " + (int) l.findVirtual(I.class, "get", MethodType.methodType(int.class)).invokeExact(i) + " " + l.findVarHandle(V.class, "i", I.class).varType());
    System.out.println(MethodType.fromMethodDescriptorString("(LI;I[LI;[I)LV;", TestOneLetterClasses.class.getClassLoader()));
    java.util.function.Function<I, Integer> f = I::get; java.util.function.Supplier<I> s = I::new; System.out.println(f.apply(s.get()) + " " + I.class.getMethod("hashCode").getDeclaringClass());
    Object proxy = Proxy.newProxyInstance(Z.class.getClassLoader(), new Class<?>[] { Z.class }, (q, me, ar) -> me.getReturnType().getSimpleName()); System.out.println(((Z) proxy).z());
    for (String x : new String[] { "I", "int", "[I", "[LI;", "V", "[V", "void", "Q", "[[J", "[[LJ;", "[Lint;", "[int", "LI;" }) name(x);
    try { TestOneLetterClasses.class.getClassLoader().loadClass("int"); } catch (ClassNotFoundException x) { System.out.println(x); }
    System.out.println(TestOneLetterClasses.class.getClassLoader().loadClass("B"));
    try { new Object() { void x() { throw new IllegalStateException(new I().getClass().getName()); } }.x(); } catch (IllegalStateException x) { System.out.println(x + " " + x.getStackTrace()[0].getMethodName()); }
    long sum = 0; for (int k = 0; k < 200000; k++) { I[] arr = { new B(), new I() }; Object q = k % 2 == 0 ? arr : new int[] { k }; if (q instanceof I[] r) sum += r[1].get(); else if (q instanceof int[] r) sum += r[0]; if (arr[0] instanceof Z) sum++; } System.out.println(sum);
  }
}
