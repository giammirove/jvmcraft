import java.util.*;
import java.util.stream.*;

public class ComparatorTest {
    record Item(String name, int priority) {}
    
    public static void main(String[] args) {
        List<Item> items = List.of(
            new Item("c", 3),
            new Item("a", 1),
            new Item("b", 2)
        );
        
        // This uses Comparator.comparing with a lambda + Integer bootstrap arg
        List<Item> sorted = items.stream()
            .sorted(Comparator.comparing(Item::priority))
            .collect(Collectors.toList());
        
        for (Item item : sorted) {
            System.out.println(item.name() + ":" + item.priority());
        }
        System.out.println("OK");
    }
}
