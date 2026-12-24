/** A lock that is held when compiled code is deoptimized and then left through an OSR entry. */
public class TestC2OsrMonitor {
  static int[] a = new int[8];
  static final Object lock = new Object();

  // `p` isn't used after it is locked; javac keeps the object in another local for the unlock.
  static int run(Object p, int s) {
    int x = s;
    synchronized (p) {
      try {
        for (int k = -1; k < 8; k++) a[k] = k;
      } catch (RuntimeException e) { x += 7; }
      for (int i = 0; i < 100_000; i++) x += i & 1;
    }
    return x;
  }

  public static int test() throws Exception {
    for (int i = 0; i < 20; i++) {
      if (run(lock, i) != i + 50_007) return 1;
      if (Thread.holdsLock(lock)) return 2;
    }
    boolean[] entered = new boolean[1];
    Thread t = new Thread(() -> { synchronized (lock) { entered[0] = true; } });
    t.start();
    t.join();
    return entered[0] ? 0 : 3;
  }

  public static void main(String[] args) throws Exception { System.out.println("result " + test()); }
}
