public class TestSlotInterface {

  // Simulates the Socket/NioSocketImpl pattern with interfaces

  interface Stream {
    int read();
  }

  static class Impl {
    Object cachedStream;

    // Simulates NioSocketImpl.getOutputStream() creating an anonymous class
    Stream getStream() {
      if (cachedStream == null) {
        cachedStream = new Stream() {
          public int read() { return 42; }
        };
      }
      return (Stream) cachedStream;
    }
  }

  static class Wrapper {
    Stream inner;
    Wrapper(Stream s) {
      this.inner = s;
    }
  }

  // THE test: new Wrapper(impl.getStream())
  // getStream creates an anonymous class (like NioSocketImpl.getOutputStream)
  // wrapper stores it in a field (like FilterOutputStream.out)
  public static int testAnonymousClassReturn() {
    Impl impl = new Impl();
    Stream s = impl.getStream();  // creates anonymous class, returns it
    if (s == null) return -1;
    Wrapper w = new Wrapper(s);
    if (w.inner == null) return -2;
    if (w.inner != s) return -3;
    int val = w.inner.read();     // invokeinterface on the anonymous class
    if (val != 42) return -4;
    return 1;
  }

  // Test: cached field (second call returns same object)
  public static int testCachedField() {
    Impl impl = new Impl();
    Stream s1 = impl.getStream();
    Stream s2 = impl.getStream();
    if (s1 == null) return -1;
    if (s2 == null) return -2;
    if (s1 != s2) return -3;  // should be same cached instance
    return 1;
  }

  // Test: interface dispatch after getting from field
  public static int testInterfaceDispatch() {
    Impl impl = new Impl();
    Stream s = impl.getStream();
    if (s == null) return -1;
    int r = s.read();  // invokeinterface
    if (r != 42) return -2;
    return 1;
  }
}
