/** VM exit: main returns with daemon threads running, sleeping and waiting, and
 *  a non-daemon thread that starts another. Shutdown hooks run last. */
public class TestVmExit {
    static void daemon(Runnable r) { Thread t = new Thread(r); t.setDaemon(true); t.start(); }
    static void sleep(long ms) { try { Thread.sleep(ms); } catch (InterruptedException e) { System.out.println("interrupted"); } }
    static volatile long sink;
    public static void main(String[] a) {
        Runtime.getRuntime().addShutdownHook(new Thread(() -> System.out.println("hook")));
        daemon(() -> { try { while (true) sink++; } finally { System.out.println("daemon unwound"); } });
        daemon(() -> { try { while (true) { byte[] b = new byte[1000]; sink += b.length; } } finally { System.out.println("daemon unwound"); } });
        daemon(() -> { try { while (true) sleep(1); } finally { System.out.println("daemon unwound"); } });
        daemon(() -> { Object o = new Object(); synchronized (o) { try { o.wait(); } catch (InterruptedException e) { } finally { System.out.println("daemon unwound"); } } });
        new Thread(() -> { sleep(50); new Thread(() -> { sleep(100); System.out.println("child of a thread"); }).start(); System.out.println("thread"); }).start();
        System.out.println("main");
        if (a.length > 0) throw new IllegalStateException("from main");
    }
}
