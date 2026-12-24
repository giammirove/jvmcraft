import java.util.function.*;
public class TestCheckSmall {
    public static int testLambdaSmall() {
        int total = 0;
        for (int i = 0; i < 5; i++) {
            final int captured = i;
            Function<Integer, Integer> f = x -> x + captured;
            Function<Integer, Integer> g = f.andThen(x -> x * 2);
            Function<Integer, Integer> h = g.andThen(x -> x - captured);
            total += h.apply(10);
        }
        // expected: 20+21+22+23+24 = 110
        return total == 110 ? 1 : -1;
    }
    public static int testHashSmall() {
        java.util.Map<String, Integer> map = new java.util.HashMap<>();
        for (int i = 0; i < 10; i++) map.put("key_" + i, i);
        int sum = 0;
        for (int i = 0; i < 10; i++) {
            Integer v = map.get("key_" + i);
            if (v != null) sum += v;
        }
        return sum == 45 ? 1 : -1;
    }
    public static void main(String[] args) {
        System.out.println("lambda=" + testLambdaSmall());
        System.out.println("hash=" + testHashSmall());
    }
}
