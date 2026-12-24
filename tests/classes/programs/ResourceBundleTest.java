public class ResourceBundleTest {
    public static void main(String[] args) throws Exception {
        Class<?> c = Class.forName("sun.text.resources.cldr.FormatData");
        System.out.println("OK: " + c.getName());
    }
}
