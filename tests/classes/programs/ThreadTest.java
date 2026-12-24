public class ThreadTest {
    public static void main(String[] args) {
        Thread t = Thread.currentThread();
        System.out.println("thread: " + t);
        System.out.println("name: " + t.getName());
        System.out.println("classloader: " + t.getContextClassLoader());
    }
}
