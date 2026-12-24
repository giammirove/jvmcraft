import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import java.util.function.*;
import java.util.regex.*;

/**
 * Broad coverage tests batch 2:
 * - String & regex (StringBuilder, String.format, Pattern/Matcher, split, replace)
 * - Functional composition (Function.compose/andThen, Predicate.and/or/negate, Consumer)
 * - Exceptions & control flow (multi-catch, try-with-resources, suppressed)
 * - Atomic & concurrent (AtomicInteger, AtomicReference, ConcurrentHashMap)
 */
public class TestSlotBroadCoverage2 {

    // ===== String: StringBuilder =====

    public static int testStringBuilderAppend() {
        try {
            StringBuilder sb = new StringBuilder();
            sb.append("hello");
            sb.append(' ');
            sb.append(42);
            sb.append(true);
            return sb.toString().equals("hello 42true") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringBuilderAppend: " + t); return -99; }
    }

    public static int testStringBuilderInsert() {
        try {
            StringBuilder sb = new StringBuilder("hello world");
            sb.insert(5, " beautiful");
            return sb.toString().equals("hello beautiful world") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringBuilderInsert: " + t); return -99; }
    }

    public static int testStringBuilderReverse() {
        try {
            StringBuilder sb = new StringBuilder("abcde");
            sb.reverse();
            return sb.toString().equals("edcba") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringBuilderReverse: " + t); return -99; }
    }

    public static int testStringBuilderDelete() {
        try {
            StringBuilder sb = new StringBuilder("hello world");
            sb.delete(5, 11); // remove " world"
            return sb.toString().equals("hello") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringBuilderDelete: " + t); return -99; }
    }

    public static int testStringBuilderReplace() {
        try {
            StringBuilder sb = new StringBuilder("hello world");
            sb.replace(6, 11, "java");
            return sb.toString().equals("hello java") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringBuilderReplace: " + t); return -99; }
    }

    // ===== String: format =====

    public static int testStringFormatInt() {
        try {
            String s = String.format("%d + %d = %d", 3, 4, 7);
            return s.equals("3 + 4 = 7") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringFormatInt: " + t); return -99; }
    }

    public static int testStringFormatString() {
        try {
            String s = String.format("Hello, %s! You are %d years old.", "Alice", 30);
            return s.equals("Hello, Alice! You are 30 years old.") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringFormatString: " + t); return -99; }
    }

    public static int testStringFormatFloat() {
        try {
            String s = String.format("%.2f", 3.14159);
            return s.equals("3.14") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringFormatFloat: " + t); return -99; }
    }

    public static int testStringFormatHex() {
        try {
            String s = String.format("%x", 255);
            return s.equals("ff") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringFormatHex: " + t); return -99; }
    }

    // ===== String: split, replace =====

    public static int testStringSplit() {
        try {
            String[] parts = "one,two,three".split(",");
            return parts.length == 3 && parts[0].equals("one") && parts[2].equals("three") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringSplit: " + t); return -99; }
    }

    public static int testStringSplitLimit() {
        try {
            String[] parts = "a:b:c:d".split(":", 2);
            return parts.length == 2 && parts[0].equals("a") && parts[1].equals("b:c:d") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringSplitLimit: " + t); return -99; }
    }

    public static int testStringReplaceAll() {
        try {
            String s = "hello123world456".replaceAll("[0-9]+", "#");
            return s.equals("hello#world#") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringReplaceAll: " + t); return -99; }
    }

    public static int testStringReplaceFirst() {
        try {
            String s = "aaa bbb aaa".replaceFirst("aaa", "ccc");
            return s.equals("ccc bbb aaa") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStringReplaceFirst: " + t); return -99; }
    }

    // ===== Regex: Pattern & Matcher =====

    public static int testPatternMatchesSimple() {
        try {
            boolean matches = Pattern.matches("[a-z]+", "hello");
            boolean noMatch = Pattern.matches("[a-z]+", "hello123");
            return matches && !noMatch ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPatternMatchesSimple: " + t); return -99; }
    }

    public static int testMatcherFind() {
        try {
            Pattern p = Pattern.compile("\\d+");
            Matcher m = p.matcher("abc 123 def 456");
            List<String> found = new ArrayList<>();
            while (m.find()) {
                found.add(m.group());
            }
            return found.size() == 2 && found.get(0).equals("123") && found.get(1).equals("456") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMatcherFind: " + t); return -99; }
    }

    public static int testMatcherGroup() {
        try {
            Pattern p = Pattern.compile("(\\w+)@(\\w+)\\.(\\w+)");
            Matcher m = p.matcher("user@example.com");
            if (!m.matches()) return -1;
            String user = m.group(1);
            String domain = m.group(2);
            String tld = m.group(3);
            return user.equals("user") && domain.equals("example") && tld.equals("com") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMatcherGroup: " + t); return -99; }
    }

    public static int testPatternSplit() {
        try {
            Pattern p = Pattern.compile("\\s+");
            String[] words = p.split("  hello   world  ");
            // leading empty string from split
            int idx = 0;
            if (words[0].isEmpty()) idx = 1;
            return words[idx].equals("hello") && words[idx + 1].equals("world") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPatternSplit: " + t); return -99; }
    }

    // ===== Functional: Function compose/andThen =====

    public static int testFunctionAndThen() {
        try {
            Function<Integer, Integer> doubleIt = x -> x * 2;
            Function<Integer, Integer> addThree = x -> x + 3;
            Function<Integer, Integer> composed = doubleIt.andThen(addThree);
            int r = composed.apply(5); // (5*2)+3 = 13
            return r == 13 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFunctionAndThen: " + t); return -99; }
    }

    public static int testFunctionCompose() {
        try {
            Function<Integer, Integer> doubleIt = x -> x * 2;
            Function<Integer, Integer> addThree = x -> x + 3;
            Function<Integer, Integer> composed = doubleIt.compose(addThree);
            int r = composed.apply(5); // (5+3)*2 = 16
            return r == 16 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFunctionCompose: " + t); return -99; }
    }

    public static int testFunctionIdentity() {
        try {
            Function<String, String> id = Function.identity();
            return id.apply("hello").equals("hello") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFunctionIdentity: " + t); return -99; }
    }

    // ===== Functional: Predicate and/or/negate =====

    public static int testPredicateAnd() {
        try {
            Predicate<Integer> isPositive = x -> x > 0;
            Predicate<Integer> isEven = x -> x % 2 == 0;
            Predicate<Integer> both = isPositive.and(isEven);
            return both.test(4) && !both.test(3) && !both.test(-2) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPredicateAnd: " + t); return -99; }
    }

    public static int testPredicateOr() {
        try {
            Predicate<Integer> isZero = x -> x == 0;
            Predicate<Integer> isNeg = x -> x < 0;
            Predicate<Integer> either = isZero.or(isNeg);
            return either.test(0) && either.test(-1) && !either.test(1) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPredicateOr: " + t); return -99; }
    }

    public static int testPredicateNegate() {
        try {
            Predicate<String> isEmpty = String::isEmpty;
            Predicate<String> notEmpty = isEmpty.negate();
            return notEmpty.test("hi") && !notEmpty.test("") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testPredicateNegate: " + t); return -99; }
    }

    // ===== Functional: Consumer andThen =====

    public static int testConsumerAndThen() {
        try {
            StringBuilder sb = new StringBuilder();
            Consumer<String> first = s -> sb.append(s.toUpperCase());
            Consumer<String> second = s -> sb.append(s.length());
            Consumer<String> both = first.andThen(second);
            both.accept("hi");
            return sb.toString().equals("HI2") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConsumerAndThen: " + t); return -99; }
    }

    // ===== Functional: UnaryOperator =====

    public static int testUnaryOperator() {
        try {
            UnaryOperator<String> trim = String::trim;
            UnaryOperator<String> upper = String::toUpperCase;
            Function<String, String> pipeline = trim.andThen(upper);
            String r = pipeline.apply("  hello  ");
            return r.equals("HELLO") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testUnaryOperator: " + t); return -99; }
    }

    // ===== Functional: BinaryOperator =====

    public static int testBinaryOperator() {
        try {
            BinaryOperator<Integer> max = BinaryOperator.maxBy(Comparator.naturalOrder());
            int r = max.apply(3, 7);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testBinaryOperator: " + t); return -99; }
    }

    // ===== Exceptions: multi-catch =====

    static int riskyOp(int x) throws IllegalArgumentException, ArithmeticException {
        if (x < 0) throw new IllegalArgumentException("negative");
        if (x == 0) throw new ArithmeticException("zero");
        return 100 / x;
    }

    public static int testMultiCatch() {
        try {
            int caught = 0;
            try { riskyOp(-1); } catch (IllegalArgumentException | ArithmeticException e) { caught++; }
            try { riskyOp(0); } catch (IllegalArgumentException | ArithmeticException e) { caught++; }
            int ok = riskyOp(10);
            return caught == 2 && ok == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMultiCatch: " + t); return -99; }
    }

    // ===== Exceptions: try-with-resources =====

    static class CloseTracker implements AutoCloseable {
        boolean closed = false;
        public void close() { closed = true; }
    }

    public static int testTryWithResources() {
        try {
            CloseTracker t = new CloseTracker();
            try (CloseTracker c = t) {
                // use it
            }
            return t.closed ? 1 : -1;
        } catch (Throwable t) { System.out.println("testTryWithResources: " + t); return -99; }
    }

    public static int testTryWithResourcesException() {
        try {
            CloseTracker tracker = new CloseTracker();
            boolean caught = false;
            try (CloseTracker c = tracker) {
                throw new RuntimeException("oops");
            } catch (RuntimeException e) {
                caught = e.getMessage().equals("oops");
            }
            return caught && tracker.closed ? 1 : -1;
        } catch (Throwable t) { System.out.println("testTryWithResourcesException: " + t); return -99; }
    }

    // ===== Exceptions: suppressed =====

    static class BadClose implements AutoCloseable {
        public void close() throws Exception { throw new Exception("close failed"); }
    }

    public static int testSuppressedException() {
        try {
            Throwable primary = null;
            try (BadClose bc = new BadClose()) {
                throw new RuntimeException("primary");
            } catch (Exception e) {
                primary = e;
            }
            Throwable[] suppressed = primary.getSuppressed();
            return primary.getMessage().equals("primary")
                && suppressed.length == 1
                && suppressed[0].getMessage().equals("close failed") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testSuppressedException: " + t); return -99; }
    }

    // ===== Exceptions: custom exception hierarchy =====

    static class AppException extends Exception {
        int code;
        AppException(String msg, int code) { super(msg); this.code = code; }
        int getCode() { return code; }
    }

    static class NotFoundException extends AppException {
        NotFoundException(String what) { super(what + " not found", 404); }
    }

    public static int testCustomException() {
        try {
            boolean caught = false;
            try {
                throw new NotFoundException("item");
            } catch (AppException e) {
                caught = e.getCode() == 404 && e.getMessage().equals("item not found");
            }
            return caught ? 1 : -1;
        } catch (Throwable t) { System.out.println("testCustomException: " + t); return -99; }
    }

    // ===== Exceptions: finally always runs =====

    public static int testFinallyAlwaysRuns() {
        try {
            boolean[] ran = {false};
            try {
                throw new RuntimeException("x");
            } catch (RuntimeException e) {
                // caught
            } finally {
                ran[0] = true;
            }
            return ran[0] ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFinallyAlwaysRuns: " + t); return -99; }
    }

    // ===== Exceptions: stack trace =====

    public static int testStackTrace() {
        try {
            Exception e = new Exception("test");
            StackTraceElement[] stack = e.getStackTrace();
            // Should have at least one frame pointing to this method
            boolean found = false;
            for (StackTraceElement ste : stack) {
                if (ste.getMethodName().equals("testStackTrace")) {
                    found = true;
                    break;
                }
            }
            return found ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStackTrace: " + t); return -99; }
    }

    // ===== Atomic: AtomicInteger =====

    public static int testAtomicIntegerBasic() {
        try {
            AtomicInteger ai = new AtomicInteger(0);
            ai.set(10);
            int v = ai.get();
            return v == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicIntegerBasic: " + t); return -99; }
    }

    public static int testAtomicIntegerCAS() {
        try {
            AtomicInteger ai = new AtomicInteger(5);
            boolean ok = ai.compareAndSet(5, 10);
            boolean fail = ai.compareAndSet(5, 20); // should fail, current is 10
            return ok && !fail && ai.get() == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicIntegerCAS: " + t); return -99; }
    }

    public static int testAtomicIntegerIncrementAndGet() {
        try {
            AtomicInteger ai = new AtomicInteger(0);
            int r1 = ai.incrementAndGet();
            int r2 = ai.incrementAndGet();
            int r3 = ai.incrementAndGet();
            return r1 == 1 && r2 == 2 && r3 == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicIntegerIncrementAndGet: " + t); return -99; }
    }

    public static int testAtomicIntegerAddAndGet() {
        try {
            AtomicInteger ai = new AtomicInteger(10);
            int r = ai.addAndGet(5);
            return r == 15 && ai.get() == 15 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicIntegerAddAndGet: " + t); return -99; }
    }

    public static int testAtomicIntegerGetAndSet() {
        try {
            AtomicInteger ai = new AtomicInteger(7);
            int old = ai.getAndSet(42);
            return old == 7 && ai.get() == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicIntegerGetAndSet: " + t); return -99; }
    }

    // ===== Atomic: AtomicReference =====

    public static int testAtomicReferenceBasic() {
        try {
            AtomicReference<String> ref = new AtomicReference<>("hello");
            String v = ref.get();
            ref.set("world");
            return v.equals("hello") && ref.get().equals("world") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicReferenceBasic: " + t); return -99; }
    }

    public static int testAtomicReferenceCAS() {
        try {
            AtomicReference<String> ref = new AtomicReference<>("A");
            boolean ok = ref.compareAndSet("A", "B");
            boolean fail = ref.compareAndSet("A", "C"); // should fail
            return ok && !fail && ref.get().equals("B") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicReferenceCAS: " + t); return -99; }
    }

    public static int testAtomicReferenceCASNull() {
        try {
            AtomicReference<String> ref = new AtomicReference<>(null);
            boolean ok = ref.compareAndSet(null, "value");
            return ok && ref.get().equals("value") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testAtomicReferenceCASNull: " + t); return -99; }
    }

    // ===== Concurrent: ConcurrentHashMap =====

    public static int testConcurrentHashMapPutGet() {
        try {
            ConcurrentHashMap<String, Integer> map = new ConcurrentHashMap<>();
            map.put("a", 1);
            map.put("b", 2);
            map.put("c", 3);
            return map.get("b") == 2 && map.size() == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcurrentHashMapPutGet: " + t); return -99; }
    }

    public static int testConcurrentHashMapComputeIfAbsent() {
        try {
            ConcurrentHashMap<String, Integer> map = new ConcurrentHashMap<>();
            map.put("x", 10);
            Integer existing = map.computeIfAbsent("x", k -> 99);
            Integer fresh = map.computeIfAbsent("y", k -> 42);
            return existing == 10 && fresh == 42 && map.get("y") == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcurrentHashMapComputeIfAbsent: " + t); return -99; }
    }

    public static int testConcurrentHashMapPutIfAbsent() {
        try {
            ConcurrentHashMap<String, String> map = new ConcurrentHashMap<>();
            String r1 = map.putIfAbsent("k", "v1"); // null (was absent)
            String r2 = map.putIfAbsent("k", "v2"); // "v1" (already present)
            return r1 == null && r2.equals("v1") && map.get("k").equals("v1") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConcurrentHashMapPutIfAbsent: " + t); return -99; }
    }

    // ===== Concurrent: Collections.synchronizedList =====

    public static int testSynchronizedList() {
        try {
            List<Integer> syncList = Collections.synchronizedList(new ArrayList<>());
            syncList.add(1);
            syncList.add(2);
            syncList.add(3);
            return syncList.size() == 3 && syncList.get(1) == 2 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testSynchronizedList: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testStringBuilderAppend: " + testStringBuilderAppend());
        System.out.println("testStringBuilderInsert: " + testStringBuilderInsert());
        System.out.println("testStringBuilderReverse: " + testStringBuilderReverse());
        System.out.println("testStringBuilderDelete: " + testStringBuilderDelete());
        System.out.println("testStringBuilderReplace: " + testStringBuilderReplace());
        System.out.println("testStringFormatInt: " + testStringFormatInt());
        System.out.println("testStringFormatString: " + testStringFormatString());
        System.out.println("testStringFormatFloat: " + testStringFormatFloat());
        System.out.println("testStringFormatHex: " + testStringFormatHex());
        System.out.println("testStringSplit: " + testStringSplit());
        System.out.println("testStringSplitLimit: " + testStringSplitLimit());
        System.out.println("testStringReplaceAll: " + testStringReplaceAll());
        System.out.println("testStringReplaceFirst: " + testStringReplaceFirst());
        System.out.println("testPatternMatchesSimple: " + testPatternMatchesSimple());
        System.out.println("testMatcherFind: " + testMatcherFind());
        System.out.println("testMatcherGroup: " + testMatcherGroup());
        System.out.println("testPatternSplit: " + testPatternSplit());
        System.out.println("testFunctionAndThen: " + testFunctionAndThen());
        System.out.println("testFunctionCompose: " + testFunctionCompose());
        System.out.println("testFunctionIdentity: " + testFunctionIdentity());
        System.out.println("testPredicateAnd: " + testPredicateAnd());
        System.out.println("testPredicateOr: " + testPredicateOr());
        System.out.println("testPredicateNegate: " + testPredicateNegate());
        System.out.println("testConsumerAndThen: " + testConsumerAndThen());
        System.out.println("testUnaryOperator: " + testUnaryOperator());
        System.out.println("testBinaryOperator: " + testBinaryOperator());
        System.out.println("testMultiCatch: " + testMultiCatch());
        System.out.println("testTryWithResources: " + testTryWithResources());
        System.out.println("testTryWithResourcesException: " + testTryWithResourcesException());
        System.out.println("testSuppressedException: " + testSuppressedException());
        System.out.println("testCustomException: " + testCustomException());
        System.out.println("testFinallyAlwaysRuns: " + testFinallyAlwaysRuns());
        System.out.println("testStackTrace: " + testStackTrace());
        System.out.println("testAtomicIntegerBasic: " + testAtomicIntegerBasic());
        System.out.println("testAtomicIntegerCAS: " + testAtomicIntegerCAS());
        System.out.println("testAtomicIntegerIncrementAndGet: " + testAtomicIntegerIncrementAndGet());
        System.out.println("testAtomicIntegerAddAndGet: " + testAtomicIntegerAddAndGet());
        System.out.println("testAtomicIntegerGetAndSet: " + testAtomicIntegerGetAndSet());
        System.out.println("testAtomicReferenceBasic: " + testAtomicReferenceBasic());
        System.out.println("testAtomicReferenceCAS: " + testAtomicReferenceCAS());
        System.out.println("testAtomicReferenceCASNull: " + testAtomicReferenceCASNull());
        System.out.println("testConcurrentHashMapPutGet: " + testConcurrentHashMapPutGet());
        System.out.println("testConcurrentHashMapComputeIfAbsent: " + testConcurrentHashMapComputeIfAbsent());
        System.out.println("testConcurrentHashMapPutIfAbsent: " + testConcurrentHashMapPutIfAbsent());
        System.out.println("testSynchronizedList: " + testSynchronizedList());
    }
}
