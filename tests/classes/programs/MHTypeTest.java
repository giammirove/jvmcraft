import java.lang.invoke.*;

/**
 * Tests MethodHandle.type() access - the path that fails in Log4j's
 * compiled LambdaForm when calling MethodType.descriptorString().
 */
public class MHTypeTest {
    private String name;

    public static void main(String[] args) throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();

        // Get a setter MH
        MethodHandle setter = lookup.findSetter(MHTypeTest.class, "name", String.class);
        System.out.println("setter type: " + setter.type());
        System.out.println("setter type desc: " + setter.type().descriptorString());

        // Get a getter MH
        MethodHandle getter = lookup.findGetter(MHTypeTest.class, "name", String.class);
        System.out.println("getter type: " + getter.type());
        System.out.println("getter type desc: " + getter.type().descriptorString());

        // Actually use the setter
        MHTypeTest obj = new MHTypeTest();
        setter.invoke(obj, "hello");
        System.out.println("name: " + obj.name);

        // Use the getter
        String val = (String) getter.invoke(obj);
        System.out.println("got: " + val);

        System.out.println("OK");
    }
}
