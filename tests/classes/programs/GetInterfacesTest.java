import java.util.Arrays;

public class GetInterfacesTest {
    interface Foo {}
    interface Bar {}
    static class MyClass implements Foo, Bar {}

    public static void main(String[] args) {
        Class<?>[] ifaces = MyClass.class.getInterfaces();
        if (ifaces.length != 2) throw new RuntimeException("Expected 2 interfaces, got " + ifaces.length);
        if (ifaces[0] != Foo.class) throw new RuntimeException("Expected Foo, got " + ifaces[0]);
        if (ifaces[1] != Bar.class) throw new RuntimeException("Expected Bar, got " + ifaces[1]);

        // Test class with no interfaces
        Class<?>[] none = Object.class.getInterfaces();
        if (none.length != 0) throw new RuntimeException("Object should have 0 interfaces, got " + none.length);

        // Test interface extending interface
        Class<?>[] strIfaces = String.class.getInterfaces();
        if (strIfaces.length == 0) throw new RuntimeException("String should have interfaces");

        System.out.println("OK");
    }
}
