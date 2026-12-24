import java.lang.reflect.*;
import java.util.Arrays;

/** Executable.getParameters: javac writes the names of a record's constructor, and those of an enum's valueOf. */
public class ParametersTest {
  record Point(int x, String y) {}
  enum Color { RED }
  class Inner { Inner(int a) {} }
  static void plain(int a, long[] b) {}

  static void print(Executable e) {
    System.out.println(e);
    for (Parameter p : e.getParameters())
      System.out.println("  " + p + " " + p.isNamePresent() + " " + p.getModifiers() + " " + p.isImplicit() + " " + p.isSynthetic());
  }
  public static void main(String[] args) throws Exception {
    for (Class<?> c : new Class<?>[] { Point.class, Color.class, Inner.class }) for (Executable e : c.getDeclaredConstructors()) print(e);
    print(Color.class.getMethod("valueOf", String.class));
    print(ParametersTest.class.getDeclaredMethod("plain", int.class, long[].class));
    print(String.class.getMethod("length"));
  }
}
