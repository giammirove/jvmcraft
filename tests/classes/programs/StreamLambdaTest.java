import java.util.*;
import java.util.stream.*;
import java.util.function.*;

public class StreamLambdaTest {
    private List<String> sources = Arrays.asList("alpha", "beta", "gamma");

    public String get(String key) {
        List<String> tokens = Arrays.asList(key.split("\\."));
        return sources.stream()
            .sorted(Comparator.naturalOrder())
            .map(source -> lookup(source, tokens, key))
            .filter(Objects::nonNull)
            .findFirst()
            .orElse(null);
    }

    private String lookup(String source, List<String> tokens, String key) {
        if (source.equals("beta") && key.equals("test.prop")) return "found";
        return null;
    }

    public static void main(String[] args) {
        StreamLambdaTest t = new StreamLambdaTest();
        String result = t.get("test.prop");
        if (!"found".equals(result)) throw new RuntimeException("Failed: " + result);
        String missing = t.get("missing");
        if (missing != null) throw new RuntimeException("Should be null: " + missing);
        System.out.println("OK");
    }
}
