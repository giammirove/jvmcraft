import java.util.*;
import java.util.stream.*;
import java.util.function.*;

public class PrivateLambdaTest {
    private List<String> items = Arrays.asList("a", "b", "c");
    private String prefix = "X_";

    // Private instance method used as lambda implementation
    private String transform(String item) {
        return prefix + item;
    }

    public List<String> process() {
        // This generates REF_invokeSpecial for the lambda
        return items.stream()
            .map(this::transform)
            .collect(Collectors.toList());
    }

    // Lambda capturing this + other args (like Environment.get does)
    public String find(String key) {
        List<String> tokens = Arrays.asList(key.split("_"));
        return items.stream()
            .map(source -> lookup(source, tokens, key))
            .filter(Objects::nonNull)
            .findFirst()
            .orElse(null);
    }

    private String lookup(String source, List<String> tokens, String key) {
        if (source.equals("b") && tokens.size() > 1) return key + "_found";
        return null;
    }

    public static void main(String[] args) {
        PrivateLambdaTest t = new PrivateLambdaTest();

        List<String> result = t.process();
        if (!result.equals(Arrays.asList("X_a", "X_b", "X_c")))
            throw new RuntimeException("process failed: " + result);

        String found = t.find("test_prop");
        if (!"test_prop_found".equals(found))
            throw new RuntimeException("find failed: " + found);

        System.out.println("OK");
    }
}
