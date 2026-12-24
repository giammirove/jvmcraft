import java.util.*;
import java.util.function.*;
import java.util.stream.*;

/**
 * Additional lambda / invokedynamic tests — streams, Comparator, complex captures.
 */
public class TestSlotLambda2 {

    // Stream.map + collect with lambda
    public static int testStreamMap() {
        try {
            List<String> input = List.of("a", "bb", "ccc");
            List<Integer> lengths = input.stream()
                .map(s -> s.length())
                .collect(Collectors.toList());
            return (lengths.size() == 3 && lengths.get(0) == 1
                && lengths.get(1) == 2 && lengths.get(2) == 3) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamMap: " + t); return -99; }
    }

    // Stream.filter with lambda
    public static int testStreamFilter() {
        try {
            List<Integer> input = List.of(1, 2, 3, 4, 5, 6);
            List<Integer> evens = input.stream()
                .filter(x -> x % 2 == 0)
                .collect(Collectors.toList());
            return (evens.size() == 3 && evens.get(0) == 2
                && evens.get(1) == 4 && evens.get(2) == 6) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamFilter: " + t); return -99; }
    }

    // Stream.reduce
    public static int testStreamReduce() {
        try {
            List<Integer> input = List.of(1, 2, 3, 4, 5);
            int sum = input.stream().reduce(0, (a, b) -> a + b);
            return sum == 15 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamReduce: " + t); return -99; }
    }

    // Comparator lambda with sort
    public static int testComparatorLambda() {
        try {
            List<String> items = new ArrayList<>(List.of("banana", "apple", "cherry"));
            items.sort((a, b) -> a.compareTo(b));
            return ("apple".equals(items.get(0)) && "banana".equals(items.get(1))
                && "cherry".equals(items.get(2))) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testComparatorLambda: " + t); return -99; }
    }

    // Multi-level capture: lambda captures local + loop variable
    public static int testMultiCapture() {
        try {
            String prefix = "item_";
            List<String> results = new ArrayList<>();
            for (int i = 0; i < 3; i++) {
                final int idx = i;
                Supplier<String> s = () -> prefix + idx;
                results.add(s.get());
            }
            return ("item_0".equals(results.get(0)) && "item_1".equals(results.get(1))
                && "item_2".equals(results.get(2))) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMultiCapture: " + t); return -99; }
    }

    // Method reference to instance method on captured object
    public static int testInstanceMethodRef() {
        try {
            String str = "HELLO";
            Supplier<String> lower = str::toLowerCase;
            return "hello".equals(lower.get()) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testInstanceMethodRef: " + t); return -99; }
    }

    // Function.andThen chaining
    public static int testFunctionComposition() {
        try {
            Function<Integer, Integer> doubleIt = x -> x * 2;
            Function<Integer, Integer> addThree = x -> x + 3;
            Function<Integer, Integer> combined = doubleIt.andThen(addThree);
            int r = combined.apply(5); // (5*2) + 3 = 13
            return r == 13 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFunctionComposition: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testStreamMap: " + testStreamMap());
        System.out.println("testStreamFilter: " + testStreamFilter());
        System.out.println("testStreamReduce: " + testStreamReduce());
        System.out.println("testComparatorLambda: " + testComparatorLambda());
        System.out.println("testMultiCapture: " + testMultiCapture());
        System.out.println("testInstanceMethodRef: " + testInstanceMethodRef());
        System.out.println("testFunctionComposition: " + testFunctionComposition());
    }
}
