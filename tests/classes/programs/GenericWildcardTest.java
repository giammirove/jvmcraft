import java.lang.reflect.*;
import java.util.List;

/**
 * Tests generic type resolution - the exact issue that fails during Log4j plugin
 * building via ParameterizedTypeImpl.hashCode -> WildcardTypeImpl.getUpperBounds
 * -> LazyReflectiveObjectGenerator.reifyBounds -> accept() call.
 */
public class GenericWildcardTest {
    // Field with wildcard generic type
    private List<? extends Comparable<?>> wildcardField;

    // Field with parameterized type
    private java.util.Map<String, List<Integer>> complexField;

    public static void main(String[] args) throws Exception {
        // Get the generic type of a field with wildcards
        Field f = GenericWildcardTest.class.getDeclaredField("wildcardField");
        Type genericType = f.getGenericType();
        System.out.println("type: " + genericType);
        System.out.println("hashCode: " + genericType.hashCode());

        // Get complex field generic type
        Field f2 = GenericWildcardTest.class.getDeclaredField("complexField");
        Type genericType2 = f2.getGenericType();
        System.out.println("type2: " + genericType2);
        System.out.println("hashCode2: " + genericType2.hashCode());

        System.out.println("OK");
    }
}
