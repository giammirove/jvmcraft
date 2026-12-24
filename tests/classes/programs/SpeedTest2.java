import java.util.HashMap;
import java.util.ArrayList;

public class SpeedTest2 {
    static int fibonacci(int n) {
        if (n <= 1) return n;
        int a = 0, b = 1;
        for (int i = 2; i <= n; i++) {
            int c = a + b;
            a = b;
            b = c;
        }
        return b;
    }

    static String repeat(String s, int times) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < times; i++) {
            sb.append(s);
        }
        return sb.toString();
    }

    public static void main(String[] args) {
        // 1. Arithmetic + method calls
        long sum = 0;
        for (int i = 0; i < 100000; i++) {
            sum += fibonacci(20);
        }

        // 2. Object creation + HashMap
        HashMap<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 10000; i++) {
            map.put("key" + i, i * i);
        }
        int mapSum = 0;
        for (int v : map.values()) {
            mapSum += v;
        }

        // 3. ArrayList + polymorphism
        ArrayList<Object> list = new ArrayList<>();
        for (int i = 0; i < 10000; i++) {
            if (i % 3 == 0) list.add(Integer.valueOf(i));
            else if (i % 3 == 1) list.add("str" + i);
            else list.add(Long.valueOf(i * 100L));
        }
        int count = 0;
        for (Object o : list) {
            if (o instanceof Integer) count++;
        }

        // 4. String operations
        String result = repeat("ab", 500);

        System.out.println("OK: " + sum + " " + mapSum + " " + count + " " + result.length());
    }
}
