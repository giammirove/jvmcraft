import java.util.Arrays;

/** Inner classes that nothing has used yet. */
public class TestDeclaredClasses {
    static class First { }
    static class Second { static class Deep { } }

    public static void testUnusedInnerClasses() throws Exception {
        for (String name : new String[] {"java.util.Locale", "java.util.concurrent.ConcurrentHashMap", "TestDeclaredClasses"}) {
            System.out.println(Arrays.toString(Class.forName(name).getDeclaredClasses()));
            System.out.println(Arrays.toString(Class.forName(name).getNestMembers()));
        }
        Class<?> deep = Class.forName("TestDeclaredClasses$Second$Deep", false, TestDeclaredClasses.class.getClassLoader());
        System.out.println(deep.getDeclaringClass() + " " + deep.getNestHost());
        Class<?> node = Class.forName("java.util.TreeMap$Entry", false, null);
        System.out.println(node.getDeclaringClass() + " " + node.getNestHost());
    }
}
