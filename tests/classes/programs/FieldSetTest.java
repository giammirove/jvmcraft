import java.lang.reflect.*;

/**
 * Tests Field.set via reflection - the exact path that fails in Log4j
 * PluginBuilder.injectFields. Field.set uses MethodHandleObjectFieldAccessorImpl
 * which dispatches through LambdaForm → DirectMethodHandle$Holder.invokeVirtual.
 */
public class FieldSetTest {
    private String name;
    private int count;
    private boolean flag;

    public static void main(String[] args) throws Exception {
        FieldSetTest obj = new FieldSetTest();

        // Test 1: Set a String field
        Field nameField = FieldSetTest.class.getDeclaredField("name");
        nameField.setAccessible(true);
        nameField.set(obj, "hello");
        System.out.println("name: " + obj.name);

        // Test 2: Set an int field
        Field countField = FieldSetTest.class.getDeclaredField("count");
        countField.setAccessible(true);
        countField.set(obj, 42);
        System.out.println("count: " + obj.count);

        // Test 3: Set a boolean field
        Field flagField = FieldSetTest.class.getDeclaredField("flag");
        flagField.setAccessible(true);
        flagField.set(obj, true);
        System.out.println("flag: " + obj.flag);

        System.out.println("OK");
    }
}
