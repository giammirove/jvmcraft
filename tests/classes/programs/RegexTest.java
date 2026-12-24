import java.util.UUID;

public class RegexTest {
    public static void main(String[] args) {
        // Exactly what t.<init> does
        String uuid = UUID.randomUUID().toString();
        String result = uuid.replaceAll("-", "");
        System.out.println("OK: " + result);
    }
}
