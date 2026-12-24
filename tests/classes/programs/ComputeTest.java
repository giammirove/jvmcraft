import java.util.*;

public class ComputeTest {
    public static void main(String[] args) {
        Map<String, List<String>> map = new HashMap<>();
        List<String> list = map.computeIfAbsent("key1", k -> new ArrayList<>());
        list.add("hello");
        System.out.println("list: " + list);
        
        Map<Integer, List<String>> map2 = new HashMap<>();
        List<String> list2 = map2.computeIfAbsent(42, k -> new ArrayList<>());
        list2.add("world");
        System.out.println("list2: " + list2);
        
        System.out.println("OK");
    }
}
