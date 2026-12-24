import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;
import java.util.stream.*;

/**
 * Broad coverage tests from OpenJDK test suite:
 * - Array MH operations (arrayConstructor, arrayLength, arrayElementGetter/Setter)
 * - Collections (HashMap, TreeMap, ArrayList, LinkedList, List.of, Map.of)
 * - Streams (Stream.of, filter, map, reduce, collect, toList)
 * - Reflection & Proxy (Method.invoke, Constructor, Proxy.newProxyInstance)
 */
public class TestSlotBroadCoverage {

    static final MethodHandles.Lookup LOOKUP = MethodHandles.lookup();

    // ===== Array MH: arrayConstructor (OpenJDK ArrayConstructorTest) =====

    public static int testArrayConstructorInt() {
        try {
            MethodHandle h = MethodHandles.arrayConstructor(int[].class);
            int[] a = (int[]) h.invoke(5);
            return a.length == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayConstructorInt: " + t); return -99; }
    }

    public static int testArrayConstructorString() {
        try {
            MethodHandle h = MethodHandles.arrayConstructor(String[].class);
            String[] a = (String[]) h.invoke(17);
            return a.length == 17 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayConstructorString: " + t); return -99; }
    }

    // ===== Array MH: arrayLength (OpenJDK ArrayLengthTest) =====

    public static int testArrayLengthInt() {
        try {
            MethodHandle len = MethodHandles.arrayLength(int[].class);
            int[] arr = new int[10];
            int r = (int) len.invoke(arr);
            return r == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayLengthInt: " + t); return -99; }
    }

    public static int testArrayLengthObject() {
        try {
            MethodHandle len = MethodHandles.arrayLength(Object[].class);
            Object[] arr = new Object[7];
            int r = (int) len.invoke(arr);
            return r == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayLengthObject: " + t); return -99; }
    }

    public static int testArrayLengthViaConstructor() {
        try {
            MethodHandle ctor = MethodHandles.arrayConstructor(long[].class);
            MethodHandle len = MethodHandles.arrayLength(long[].class);
            long[] arr = (long[]) ctor.invoke(42);
            int r = (int) len.invoke(arr);
            return r == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayLengthViaConstructor: " + t); return -99; }
    }

    // ===== Array MH: arrayElementGetter/Setter =====

    public static int testArrayElementGetterInt() {
        try {
            MethodHandle getter = MethodHandles.arrayElementGetter(int[].class);
            int[] arr = {10, 20, 30, 40, 50};
            int v = (int) getter.invoke(arr, 3);
            return v == 40 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayElementGetterInt: " + t); return -99; }
    }

    public static int testArrayElementSetterInt() {
        try {
            MethodHandle setter = MethodHandles.arrayElementSetter(int[].class);
            MethodHandle getter = MethodHandles.arrayElementGetter(int[].class);
            int[] arr = new int[3];
            setter.invoke(arr, 1, 99);
            int v = (int) getter.invoke(arr, 1);
            return v == 99 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayElementSetterInt: " + t); return -99; }
    }

    public static int testArrayElementGetterString() {
        try {
            MethodHandle getter = MethodHandles.arrayElementGetter(String[].class);
            String[] arr = {"hello", "world", "test"};
            String v = (String) getter.invoke(arr, 1);
            return "world".equals(v) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayElementGetterString: " + t); return -99; }
    }

    public static int testArrayElementSetterString() {
        try {
            MethodHandle setter = MethodHandles.arrayElementSetter(String[].class);
            MethodHandle getter = MethodHandles.arrayElementGetter(String[].class);
            String[] arr = new String[2];
            setter.invoke(arr, 0, "abc");
            String v = (String) getter.invoke(arr, 0);
            return "abc".equals(v) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayElementSetterString: " + t); return -99; }
    }

    // ===== Collections: HashMap =====

    public static int testHashMapPutGet() {
        try {
            HashMap<String, Integer> map = new HashMap<>();
            map.put("one", 1);
            map.put("two", 2);
            map.put("three", 3);
            int r = map.get("two");
            return r == 2 && map.size() == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testHashMapPutGet: " + t); return -99; }
    }

    public static int testHashMapContainsKey() {
        try {
            HashMap<Integer, String> map = new HashMap<>();
            map.put(42, "answer");
            map.put(7, "lucky");
            boolean has = map.containsKey(42);
            boolean hasNot = map.containsKey(99);
            return has && !hasNot ? 1 : -1;
        } catch (Throwable t) { System.out.println("testHashMapContainsKey: " + t); return -99; }
    }

    public static int testHashMapRemove() {
        try {
            HashMap<String, String> map = new HashMap<>();
            map.put("a", "alpha");
            map.put("b", "beta");
            map.remove("a");
            return map.size() == 1 && !map.containsKey("a") && map.containsKey("b") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testHashMapRemove: " + t); return -99; }
    }

    public static int testHashMapIteration() {
        try {
            HashMap<String, Integer> map = new HashMap<>();
            map.put("x", 10);
            map.put("y", 20);
            map.put("z", 30);
            int sum = 0;
            for (Integer v : map.values()) {
                sum += v;
            }
            return sum == 60 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testHashMapIteration: " + t); return -99; }
    }

    // ===== Collections: TreeMap (sorted) =====

    public static int testTreeMapOrder() {
        try {
            TreeMap<Integer, String> map = new TreeMap<>();
            map.put(3, "three");
            map.put(1, "one");
            map.put(2, "two");
            int first = map.firstKey();
            int last = map.lastKey();
            return first == 1 && last == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testTreeMapOrder: " + t); return -99; }
    }

    public static int testTreeMapSubMap() {
        try {
            TreeMap<Integer, String> map = new TreeMap<>();
            for (int i = 1; i <= 10; i++) map.put(i, "v" + i);
            // subMap(3, true, 7, true) should give keys 3,4,5,6,7
            var sub = map.subMap(3, true, 7, true);
            return sub.size() == 5 && sub.firstKey() == 3 && sub.lastKey() == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testTreeMapSubMap: " + t); return -99; }
    }

    // ===== Collections: ArrayList =====

    public static int testArrayListAddGet() {
        try {
            ArrayList<String> list = new ArrayList<>();
            list.add("a");
            list.add("b");
            list.add("c");
            return list.size() == 3 && list.get(1).equals("b") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayListAddGet: " + t); return -99; }
    }

    public static int testArrayListRemove() {
        try {
            ArrayList<Integer> list = new ArrayList<>();
            list.add(10);
            list.add(20);
            list.add(30);
            list.remove(1); // remove index 1 (value 20)
            return list.size() == 2 && list.get(0) == 10 && list.get(1) == 30 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayListRemove: " + t); return -99; }
    }

    public static int testArrayListSort() {
        try {
            ArrayList<Integer> list = new ArrayList<>();
            list.add(5);
            list.add(2);
            list.add(8);
            list.add(1);
            Collections.sort(list);
            return list.get(0) == 1 && list.get(1) == 2 && list.get(2) == 5 && list.get(3) == 8 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testArrayListSort: " + t); return -99; }
    }

    // ===== Collections: LinkedList =====

    public static int testLinkedListAddFirst() {
        try {
            LinkedList<String> list = new LinkedList<>();
            list.add("b");
            list.addFirst("a");
            list.addLast("c");
            return list.size() == 3 && list.getFirst().equals("a") && list.getLast().equals("c") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testLinkedListAddFirst: " + t); return -99; }
    }

    // ===== Collections: Immutable (List.of, Map.of) =====

    public static int testListOf() {
        try {
            List<Integer> list = List.of(1, 2, 3, 4, 5);
            int sum = 0;
            for (int x : list) sum += x;
            return sum == 15 && list.size() == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testListOf: " + t); return -99; }
    }

    public static int testMapOf() {
        try {
            Map<String, Integer> map = Map.of("a", 1, "b", 2, "c", 3);
            return map.size() == 3 && map.get("b") == 2 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMapOf: " + t); return -99; }
    }

    // ===== Streams: basic pipeline =====

    public static int testStreamFilter() {
        try {
            List<Integer> nums = List.of(1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
            List<Integer> evens = nums.stream()
                .filter(n -> n % 2 == 0)
                .collect(Collectors.toList());
            return evens.size() == 5 && evens.get(0) == 2 && evens.get(4) == 10 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamFilter: " + t); return -99; }
    }

    public static int testStreamMap() {
        try {
            List<String> words = List.of("hello", "world", "hi");
            List<Integer> lengths = words.stream()
                .map(String::length)
                .collect(Collectors.toList());
            return lengths.get(0) == 5 && lengths.get(1) == 5 && lengths.get(2) == 2 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamMap: " + t); return -99; }
    }

    public static int testStreamReduce() {
        try {
            List<Integer> nums = List.of(1, 2, 3, 4, 5);
            int sum = nums.stream().reduce(0, Integer::sum);
            return sum == 15 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamReduce: " + t); return -99; }
    }

    public static int testStreamCount() {
        try {
            long count = Stream.of("a", "bb", "ccc", "dddd")
                .filter(s -> s.length() > 1)
                .count();
            return count == 3 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamCount: " + t); return -99; }
    }

    public static int testStreamToArray() {
        try {
            int[] arr = IntStream.rangeClosed(1, 5).toArray();
            return arr.length == 5 && arr[0] == 1 && arr[4] == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamToArray: " + t); return -99; }
    }

    public static int testStreamMapToInt() {
        try {
            List<String> words = List.of("a", "bb", "ccc");
            int total = words.stream().mapToInt(String::length).sum();
            return total == 6 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamMapToInt: " + t); return -99; }
    }

    // ===== Streams: collect joining =====

    public static int testStreamJoining() {
        try {
            String result = List.of("a", "b", "c").stream()
                .collect(Collectors.joining(", "));
            return "a, b, c".equals(result) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testStreamJoining: " + t); return -99; }
    }

    // ===== Reflection: Method.invoke =====

    static int addTwo(int a, int b) { return a + b; }

    public static int testMethodInvokeStatic() {
        try {
            Method m = TestSlotBroadCoverage.class.getDeclaredMethod("addTwo", int.class, int.class);
            Object r = m.invoke(null, 3, 4);
            return ((Integer) r) == 7 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeStatic: " + t); return -99; }
    }

    public static int testMethodInvokeVirtual() {
        try {
            Method m = String.class.getMethod("length");
            Object r = m.invoke("hello");
            return ((Integer) r) == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeVirtual: " + t); return -99; }
    }

    public static int testMethodInvokeOnList() {
        try {
            Method m = List.class.getMethod("size");
            List<String> list = new ArrayList<>();
            list.add("x");
            list.add("y");
            Object r = m.invoke(list);
            return ((Integer) r) == 2 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testMethodInvokeOnList: " + t); return -99; }
    }

    // ===== Reflection: Constructor.newInstance =====

    public static int testConstructorNewInstance() {
        try {
            Constructor<StringBuilder> ctor = StringBuilder.class.getConstructor(String.class);
            StringBuilder sb = ctor.newInstance("hello");
            sb.append(" world");
            return sb.toString().equals("hello world") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConstructorNewInstance: " + t); return -99; }
    }

    public static int testConstructorNewInstanceArrayList() {
        try {
            Constructor<ArrayList> ctor = ArrayList.class.getConstructor();
            ArrayList list = ctor.newInstance();
            list.add("test");
            return list.size() == 1 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testConstructorNewInstanceArrayList: " + t); return -99; }
    }

    // ===== Reflection: getDeclaredFields =====

    static class FieldHolder {
        int x = 10;
        String name = "foo";
    }

    public static int testGetDeclaredFields() {
        try {
            Field[] fields = FieldHolder.class.getDeclaredFields();
            boolean hasX = false, hasName = false;
            for (Field f : fields) {
                if (f.getName().equals("x")) hasX = true;
                if (f.getName().equals("name")) hasName = true;
            }
            return hasX && hasName ? 1 : -1;
        } catch (Throwable t) { System.out.println("testGetDeclaredFields: " + t); return -99; }
    }

    public static int testFieldGetSet() {
        try {
            FieldHolder obj = new FieldHolder();
            Field f = FieldHolder.class.getDeclaredField("x");
            f.setAccessible(true);
            f.setInt(obj, 42);
            int v = f.getInt(obj);
            return v == 42 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testFieldGetSet: " + t); return -99; }
    }

    // ===== Proxy: basic InvocationHandler (OpenJDK Boxing test style) =====

    interface Greeter {
        String greet(String name);
    }

    public static int testProxyBasic() {
        try {
            Greeter proxy = (Greeter) Proxy.newProxyInstance(
                Greeter.class.getClassLoader(),
                new Class<?>[] { Greeter.class },
                (Object p, Method m, Object[] args) -> {
                    if (m.getName().equals("greet")) {
                        return "Hello, " + args[0] + "!";
                    }
                    return null;
                });
            String result = proxy.greet("World");
            return "Hello, World!".equals(result) ? 1 : -1;
        } catch (Throwable t) { System.out.println("testProxyBasic: " + t); return -99; }
    }

    interface Calculator {
        int add(int a, int b);
        int multiply(int a, int b);
    }

    public static int testProxyMultipleMethods() {
        try {
            Calculator calc = (Calculator) Proxy.newProxyInstance(
                Calculator.class.getClassLoader(),
                new Class<?>[] { Calculator.class },
                (Object p, Method m, Object[] args) -> {
                    int a = (Integer) args[0];
                    int b = (Integer) args[1];
                    if (m.getName().equals("add")) return a + b;
                    if (m.getName().equals("multiply")) return a * b;
                    return 0;
                });
            int sum = calc.add(3, 4);
            int prod = calc.multiply(3, 4);
            return sum == 7 && prod == 12 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testProxyMultipleMethods: " + t); return -99; }
    }

    // ===== Collections: Optional =====

    public static int testOptionalPresent() {
        try {
            Optional<String> opt = Optional.of("hello");
            return opt.isPresent() && opt.get().equals("hello") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testOptionalPresent: " + t); return -99; }
    }

    public static int testOptionalEmpty() {
        try {
            Optional<String> opt = Optional.empty();
            String result = opt.orElse("default");
            return !opt.isPresent() && result.equals("default") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testOptionalEmpty: " + t); return -99; }
    }

    public static int testOptionalMap() {
        try {
            Optional<String> opt = Optional.of("hello");
            Optional<Integer> len = opt.map(String::length);
            return len.get() == 5 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testOptionalMap: " + t); return -99; }
    }

    // ===== Collections: Comparator =====

    public static int testComparatorSort() {
        try {
            List<String> list = new ArrayList<>(List.of("banana", "apple", "cherry"));
            list.sort(Comparator.comparingInt(String::length));
            return list.get(0).equals("apple") && list.get(2).equals("banana") ||
                   list.get(0).equals("apple") && list.get(2).equals("cherry") ? 1 : -1;
        } catch (Throwable t) { System.out.println("testComparatorSort: " + t); return -99; }
    }

    public static int testComparatorReversed() {
        try {
            List<Integer> list = new ArrayList<>(List.of(3, 1, 4, 1, 5));
            list.sort(Comparator.reverseOrder());
            return list.get(0) == 5 && list.get(4) == 1 ? 1 : -1;
        } catch (Throwable t) { System.out.println("testComparatorReversed: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("testArrayConstructorInt: " + testArrayConstructorInt());
        System.out.println("testArrayConstructorString: " + testArrayConstructorString());
        System.out.println("testArrayLengthInt: " + testArrayLengthInt());
        System.out.println("testArrayLengthObject: " + testArrayLengthObject());
        System.out.println("testArrayLengthViaConstructor: " + testArrayLengthViaConstructor());
        System.out.println("testArrayElementGetterInt: " + testArrayElementGetterInt());
        System.out.println("testArrayElementSetterInt: " + testArrayElementSetterInt());
        System.out.println("testArrayElementGetterString: " + testArrayElementGetterString());
        System.out.println("testArrayElementSetterString: " + testArrayElementSetterString());
        System.out.println("testHashMapPutGet: " + testHashMapPutGet());
        System.out.println("testHashMapContainsKey: " + testHashMapContainsKey());
        System.out.println("testHashMapRemove: " + testHashMapRemove());
        System.out.println("testHashMapIteration: " + testHashMapIteration());
        System.out.println("testTreeMapOrder: " + testTreeMapOrder());
        System.out.println("testTreeMapSubMap: " + testTreeMapSubMap());
        System.out.println("testArrayListAddGet: " + testArrayListAddGet());
        System.out.println("testArrayListRemove: " + testArrayListRemove());
        System.out.println("testArrayListSort: " + testArrayListSort());
        System.out.println("testLinkedListAddFirst: " + testLinkedListAddFirst());
        System.out.println("testListOf: " + testListOf());
        System.out.println("testMapOf: " + testMapOf());
        System.out.println("testStreamFilter: " + testStreamFilter());
        System.out.println("testStreamMap: " + testStreamMap());
        System.out.println("testStreamReduce: " + testStreamReduce());
        System.out.println("testStreamCount: " + testStreamCount());
        System.out.println("testStreamToArray: " + testStreamToArray());
        System.out.println("testStreamMapToInt: " + testStreamMapToInt());
        System.out.println("testStreamJoining: " + testStreamJoining());
        System.out.println("testMethodInvokeStatic: " + testMethodInvokeStatic());
        System.out.println("testMethodInvokeVirtual: " + testMethodInvokeVirtual());
        System.out.println("testMethodInvokeOnList: " + testMethodInvokeOnList());
        System.out.println("testConstructorNewInstance: " + testConstructorNewInstance());
        System.out.println("testConstructorNewInstanceArrayList: " + testConstructorNewInstanceArrayList());
        System.out.println("testGetDeclaredFields: " + testGetDeclaredFields());
        System.out.println("testFieldGetSet: " + testFieldGetSet());
        System.out.println("testProxyBasic: " + testProxyBasic());
        System.out.println("testProxyMultipleMethods: " + testProxyMultipleMethods());
        System.out.println("testOptionalPresent: " + testOptionalPresent());
        System.out.println("testOptionalEmpty: " + testOptionalEmpty());
        System.out.println("testOptionalMap: " + testOptionalMap());
        System.out.println("testComparatorSort: " + testComparatorSort());
        System.out.println("testComparatorReversed: " + testComparatorReversed());
    }
}
