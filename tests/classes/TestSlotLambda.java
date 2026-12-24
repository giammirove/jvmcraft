import java.util.function.*;
import java.util.stream.*;
import java.util.*;

/**
 * Test invokedynamic paths: LambdaMetafactory, StringConcatFactory, captures.
 * Each lambda/method-ref creates an invokedynamic call site that bootstraps
 * via LambdaMetafactory.metafactory or StringConcatFactory.makeConcatWithConstants.
 */
public class TestSlotLambda {

    // Test 1: Simple no-capture lambda (Runnable)
    public static int testSimpleLambda() {
        int[] counter = {0};
        Runnable r = () -> counter[0]++;
        r.run();
        r.run();
        r.run();
        if (counter[0] != 3) return -1;
        return 1;
    }

    // Test 2: Lambda with capture (Supplier captures a local variable)
    public static int testLambdaCapture() {
        String captured = "hello";
        Supplier<String> s = () -> captured.toUpperCase();
        String result = s.get();
        if (!"HELLO".equals(result)) return -1;

        // Second lambda capturing different value
        String captured2 = "world";
        Supplier<String> s2 = () -> captured2.toUpperCase();
        if (!"WORLD".equals(s2.get())) return -2;

        // Original still works (different capture instance)
        if (!"HELLO".equals(s.get())) return -3;
        return 1;
    }

    // Test 3: Method reference (static)
    public static int testMethodRefStatic() {
        Function<String, Integer> parser = Integer::parseInt;
        int v1 = parser.apply("42");
        if (v1 != 42) return -1;
        int v2 = parser.apply("100");
        if (v2 != 100) return -2;
        return 1;
    }

    // Test 4: Method reference (instance)
    public static int testMethodRefInstance() {
        Function<String, String> upper = String::toUpperCase;
        if (!"ABC".equals(upper.apply("abc"))) return -1;
        if (!"XYZ".equals(upper.apply("xyz"))) return -2;
        return 1;
    }

    // Test 5: StringConcatFactory (string concatenation via invokedynamic)
    public static int testStringConcat() {
        String name = "World";
        int num = 42;
        String result = "Hello " + name + " #" + num;
        if (!"Hello World #42".equals(result)) return -1;

        // Different values
        String result2 = "Hi " + "JVM" + " v" + 23;
        if (!"Hi JVM v23".equals(result2)) return -2;
        return 1;
    }

    // Test 6: Lambda in loop (same call site reused — tests ConstantCallSite caching)
    public static int testLambdaInLoop() {
        int sum = 0;
        for (int i = 0; i < 5; i++) {
            final int val = i;
            Supplier<Integer> s = () -> val * val;
            sum += s.get();
        }
        // 0 + 1 + 4 + 9 + 16 = 30
        if (sum != 30) return -1;
        return 1;
    }

    // Test 7: Predicate lambda (used with streams-like pattern)
    public static int testPredicateLambda() {
        Predicate<Integer> isEven = n -> n % 2 == 0;
        if (!isEven.test(4)) return -1;
        if (isEven.test(3)) return -2;

        // Chain predicates
        Predicate<Integer> isPositive = n -> n > 0;
        Predicate<Integer> isEvenAndPositive = isEven.and(isPositive);
        if (!isEvenAndPositive.test(4)) return -3;
        if (isEvenAndPositive.test(-2)) return -4;
        if (isEvenAndPositive.test(3)) return -5;
        return 1;
    }

    // Test 8: BiFunction lambda (two args)
    public static int testBiFunctionLambda() {
        BiFunction<Integer, Integer, Integer> add = (a, b) -> a + b;
        if (add.apply(3, 4) != 7) return -1;
        if (add.apply(10, 20) != 30) return -2;

        BiFunction<String, String, String> concat = (a, b) -> a + b;
        if (!"helloworld".equals(concat.apply("hello", "world"))) return -3;
        return 1;
    }

    // Test 9: Consumer lambda (void return)
    public static int testConsumerLambda() {
        List<String> collected = new ArrayList<>();
        Consumer<String> collector = s -> collected.add(s.toUpperCase());
        collector.accept("a");
        collector.accept("b");
        collector.accept("c");
        if (collected.size() != 3) return -1;
        if (!"A".equals(collected.get(0))) return -2;
        if (!"C".equals(collected.get(2))) return -3;
        return 1;
    }

    // Test 10: Multiple different lambdas at same call sites interleaved
    public static int testMultipleLambdaSites() {
        // This tests that different invokedynamic sites produce independent CallSites
        Function<Integer, Integer> double_ = x -> x * 2;
        Function<Integer, Integer> triple = x -> x * 3;
        Function<Integer, String> stringify = x -> "v=" + x;

        if (double_.apply(5) != 10) return -1;
        if (triple.apply(5) != 15) return -2;
        if (!"v=5".equals(stringify.apply(5))) return -3;

        // Reuse
        if (double_.apply(7) != 14) return -4;
        if (triple.apply(7) != 21) return -5;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("simpleLambda: " + testSimpleLambda());
        System.out.println("capture: " + testLambdaCapture());
        System.out.println("methodRefStatic: " + testMethodRefStatic());
        System.out.println("methodRefInstance: " + testMethodRefInstance());
        System.out.println("stringConcat: " + testStringConcat());
        System.out.println("lambdaLoop: " + testLambdaInLoop());
        System.out.println("predicate: " + testPredicateLambda());
        System.out.println("biFunction: " + testBiFunctionLambda());
        System.out.println("consumer: " + testConsumerLambda());
        System.out.println("multipleSites: " + testMultipleLambdaSites());
    }
}
