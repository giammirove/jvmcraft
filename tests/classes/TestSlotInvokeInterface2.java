import java.util.*;
import java.util.function.*;
import java.util.stream.*;

/**
 * Tests invokeinterface edge cases that cause AbstractMethodError.
 * Targets the Minecraft pattern: interface method called on an object created
 * by a lambda factory during class initialization (<clinit>).
 */
public class TestSlotInvokeInterface2 {

    // --- Test 1: Interface method on object returned from lambda factory ---
    interface Codec {
        int length();
    }

    static class StringCodec implements Codec {
        private final String value;
        StringCodec(String value) { this.value = value; }
        public int length() { return value.length(); }
    }

    @FunctionalInterface
    interface CodecFactory {
        Codec create(String name);
    }

    public static int testLambdaFactoryInterface() {
        CodecFactory factory = StringCodec::new;
        Codec c = factory.create("hello");
        // invokeinterface Codec.length()I on the object returned by lambda
        if (c.length() != 5) return -1;
        return 1;
    }

    // --- Test 2: Interface called on object created in static initializer ---
    static final Codec STATIC_CODEC;
    static {
        CodecFactory f = StringCodec::new;
        STATIC_CODEC = f.create("world!");
    }

    public static int testStaticInitInterface() {
        if (STATIC_CODEC.length() != 6) return -1;
        return 1;
    }

    // --- Test 3: Interface from stream/collector pipeline (Minecraft pattern) ---
    interface Named {
        String name();
    }

    static class Entry implements Named {
        private final String n;
        Entry(String n) { this.n = n; }
        public String name() { return n; }
    }

    public static int testStreamInterface() {
        List<Entry> entries = List.of(new Entry("a"), new Entry("bb"), new Entry("ccc"));
        // stream().map() returns objects via lambda; interface call on result
        int totalLen = entries.stream()
            .map(Named::name)
            .mapToInt(String::length)
            .sum();
        if (totalLen != 6) return -1;
        return 1;
    }

    // --- Test 4: Interface method on generic type T (erased to Object) ---
    interface Measurable {
        int measure();
    }

    static class Container<T extends Measurable> {
        private final T item;
        Container(T item) { this.item = item; }
        int getSize() {
            // At bytecode level: checkcast + invokeinterface Measurable.measure()
            return item.measure();
        }
    }

    static class Ruler implements Measurable {
        public int measure() { return 30; }
    }

    public static int testGenericInterface() {
        Container<Ruler> c = new Container<>(new Ruler());
        if (c.getSize() != 30) return -1;
        return 1;
    }

    // --- Test 5: Interface called through Function.apply chain ---
    interface Sizable {
        int size();
    }

    static class Box implements Sizable {
        private final int s;
        Box(int s) { this.s = s; }
        public int size() { return s; }
    }

    public static int testFunctionChainInterface() {
        Function<Integer, Box> maker = Box::new;
        Box b = maker.apply(42);
        Sizable s = b;
        if (s.size() != 42) return -1;
        return 1;
    }

    // --- Test 6: forEachRemaining on Spliterator (stream internals) ---
    public static int testSpliteratorInterface() {
        List<String> items = List.of("x", "yy", "zzz");
        int[] total = {0};
        Spliterator<String> spliterator = items.spliterator();
        spliterator.forEachRemaining(s -> total[0] += s.length());
        if (total[0] != 6) return -1;
        return 1;
    }

    // --- Test 7: Map.Entry interface from entrySet (common Minecraft pattern) ---
    public static int testMapEntryInterface() {
        Map<String, Integer> map = new HashMap<>();
        map.put("a", 1);
        map.put("bb", 2);
        map.put("ccc", 3);
        int keyLenSum = 0;
        for (Map.Entry<String, Integer> entry : map.entrySet()) {
            keyLenSum += entry.getKey().length();
        }
        if (keyLenSum != 6) return -1;
        return 1;
    }

    // --- Test 8: Nested lambda capturing interface reference ---
    interface Counter {
        int count();
    }

    static class SimpleCounter implements Counter {
        private final int n;
        SimpleCounter(int n) { this.n = n; }
        public int count() { return n; }
    }

    public static int testNestedLambdaInterface() {
        Counter c = new SimpleCounter(10);
        // Lambda captures 'c', then calls interface method inside
        Supplier<Integer> s = () -> c.count() + 5;
        if (s.get() != 15) return -1;
        return 1;
    }

    // --- Test 9: BiFunction creating object, then interface call ---
    @FunctionalInterface
    interface TriFunction<A, B, C, R> {
        R apply(A a, B b, C c);
    }

    static class Registration implements Codec {
        private final String name;
        private final Map<String, Object> props;
        private final Codec inner;

        Registration(String name, Map<String, Object> props, Codec inner) {
            this.name = name;
            this.props = props;
            this.inner = inner;
        }
        public int length() { return inner.length() + name.length(); }
    }

    public static int testTriFunctionFactory() {
        TriFunction<String, Map<String, Object>, Codec, Registration> factory = Registration::new;
        Codec inner = new StringCodec("base");
        Registration r = factory.apply("reg", Map.of(), inner);
        // invokeinterface Codec.length() on Registration
        Codec asCodec = r;
        if (asCodec.length() != 7) return -1; // 4 ("base") + 3 ("reg")
        return 1;
    }

    // --- Test 10: Stream.Builder + forEach — the exact Minecraft crash pattern ---
    // dwz builds from stream, calls accept() on lambda, which creates objects
    // via factory and calls interface methods on them
    interface Element {
        int weight();
    }

    static class WeightedElement implements Element {
        private final int w;
        WeightedElement(int w) { this.w = w; }
        public int weight() { return w; }
    }

    public static int testStreamBuilderForEach() {
        Stream.Builder<Integer> builder = Stream.builder();
        builder.accept(1);
        builder.accept(2);
        builder.accept(3);

        Function<Integer, Element> factory = WeightedElement::new;
        int[] totalWeight = {0};

        builder.build().forEach(i -> {
            Element e = factory.apply(i);
            totalWeight[0] += e.weight();
        });

        if (totalWeight[0] != 6) return -1;
        return 1;
    }

    // --- Test 11: Interface with covariant return type override ---
    interface Producer {
        Object produce();
    }

    interface StringProducer extends Producer {
        String produce(); // covariant override
    }

    static class HelloProducer implements StringProducer {
        public String produce() { return "hello"; }
    }

    public static int testCovariantReturn() {
        Producer p = new HelloProducer();
        Object result = p.produce();
        if (!"hello".equals(result)) return -1;

        StringProducer sp = new HelloProducer();
        String sresult = sp.produce();
        if (!"hello".equals(sresult)) return -2;
        return 1;
    }

    // --- Test 12: Abstract class implements interface but doesn't declare method ---
    interface Weighted {
        int weight();
    }

    static abstract class AbstractWeighted implements Weighted {
        // Does NOT declare weight() — left for subclass
    }

    static class ConcreteWeighted extends AbstractWeighted {
        public int weight() { return 99; }
    }

    public static int testAbstractDoesntDeclare() {
        Weighted w = new ConcreteWeighted();
        if (w.weight() != 99) return -1;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testLambdaFactoryInterface: " + testLambdaFactoryInterface());
        System.out.println("testStaticInitInterface: " + testStaticInitInterface());
        System.out.println("testStreamInterface: " + testStreamInterface());
        System.out.println("testGenericInterface: " + testGenericInterface());
        System.out.println("testFunctionChainInterface: " + testFunctionChainInterface());
        System.out.println("testSpliteratorInterface: " + testSpliteratorInterface());
        System.out.println("testMapEntryInterface: " + testMapEntryInterface());
        System.out.println("testNestedLambdaInterface: " + testNestedLambdaInterface());
        System.out.println("testTriFunctionFactory: " + testTriFunctionFactory());
        System.out.println("testStreamBuilderForEach: " + testStreamBuilderForEach());
        System.out.println("testCovariantReturn: " + testCovariantReturn());
        System.out.println("testAbstractDoesntDeclare: " + testAbstractDoesntDeclare());
    }
}
