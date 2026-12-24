import java.lang.invoke.*;
import static java.lang.invoke.MethodHandles.*;
import static java.lang.invoke.MethodType.*;
import java.util.*;

/**
 * Ported from openjdk-src/test/jdk/java/lang/invoke/:
 * - FoldTest.java (position-based foldArguments)
 * - ConstantIdentityMHTest.java (zero, empty)
 * - DropArgumentsTest.java (dropArgumentsToMatch)
 * - TryFinallyTest.java (tryFinally with sublist args)
 * - LoopCombinatorTest.java (raw MethodHandles.loop factorial)
 * - JavaDocExamplesTest.java (asVarargsCollector, asFixedArity, tableSwitch)
 * - FilterArgumentsTest.java (multi-type filters with order tracking)
 */
public class TestSlotMHOpenJDK2 {

    // === From FoldTest.java: testFold1a — fold at position 1 ===
    static int adder1(int a, int b) { return a + b; }
    static int multer4(int x, int q, int r, int s) { return x * q * r * s; }

    public static int testFoldAtPosition1() {
        try {
            MethodHandle mh_adder1 = lookup().findStatic(TestSlotMHOpenJDK2.class, "adder1",
                methodType(int.class, int.class, int.class));
            MethodHandle mh_multer = lookup().findStatic(TestSlotMHOpenJDK2.class, "multer4",
                methodType(int.class, int.class, int.class, int.class, int.class));
            // foldArguments(multer, 1, adder1): multer(a, adder1(b,c), b, c)
            // type: (int,int,int)->int
            MethodHandle fold = MethodHandles.foldArguments(mh_multer, 1, mh_adder1);
            // fold(3,4,5) => multer(3, adder1(4,5), 4, 5) = multer(3, 9, 4, 5) = 3*9*4*5 = 540
            int r = (int) fold.invoke(3, 4, 5);
            if (r != 540) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testFoldAtPosition1: " + t); return -99; }
    }

    // === From FoldTest.java: testFold0b — fold with mixed types ===
    // Key: s.equals(b2) compares String to autoboxed Boolean — always false.
    static boolean comb(String s, boolean b2) { return !s.equals(b2); }
    static int str4(boolean b1, String s, boolean b2, int x) {
        return b1 && s.equals(String.valueOf(b2)) ? x : -x;
    }

    public static int testFoldMixedTypes() {
        try {
            MethodHandle mh_comb = lookup().findStatic(TestSlotMHOpenJDK2.class, "comb",
                methodType(boolean.class, String.class, boolean.class));
            MethodHandle mh_str = lookup().findStatic(TestSlotMHOpenJDK2.class, "str4",
                methodType(int.class, boolean.class, String.class, boolean.class, int.class));
            // foldArguments(str4, 0, comb): str4(comb(s, b2), s, b2, x)
            // fold.type = (String, boolean, int) -> int
            // fold("true", true, 23):
            //   comb("true", true) = !"true".equals(Boolean.TRUE) = !false = true
            //   str4(true, "true", true, 23) = true && "true".equals("true") ? 23 : -23 = 23
            MethodHandle fold = MethodHandles.foldArguments(mh_str, 0, mh_comb);
            int r = (int) fold.invoke("true", true, 23);
            if (r != 23) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testFoldMixedTypes: " + t); return -99; }
    }

    // === From ConstantIdentityMHTest.java: testZero, testEmpty ===
    public static int testZeroAndEmpty() {
        try {
            // zero(int.class) returns a MethodHandle ()int that always returns 0
            MethodHandle zeroInt = MethodHandles.zero(int.class);
            if (!"()int".equals(zeroInt.type().toString())) return -1;
            int zi = (int) zeroInt.invoke();
            if (zi != 0) return -2;

            // zero(long.class) returns ()long returning 0L
            MethodHandle zeroLong = MethodHandles.zero(long.class);
            if (!"()long".equals(zeroLong.type().toString())) return -3;
            long zl = (long) zeroLong.invoke();
            if (zl != 0L) return -4;

            // zero(Object.class) returns ()Object returning null
            MethodHandle zeroObj = MethodHandles.zero(Object.class);
            if (!"()Object".equals(zeroObj.type().toString())) return -5;
            Object zo = zeroObj.invoke();
            if (zo != null) return -6;

            // empty: same type as input but returns default
            MethodHandle cat = lookup().findVirtual(String.class, "concat",
                methodType(String.class, String.class));
            MethodHandle emptyMH = MethodHandles.empty(cat.type());
            String es = (String) emptyMH.invoke("x", "y");
            if (es != null) return -7;

            return 1;
        } catch (Throwable t) { System.out.println("testZeroAndEmpty: " + t); return -99; }
    }

    // === From DropArgumentsTest.java: dropArgumentsToMatch ===
    public static int testDropArgumentsToMatch() {
        try {
            MethodHandle cat = lookup().findVirtual(String.class, "concat",
                methodType(String.class, String.class));
            MethodType bigType = cat.type().insertParameterTypes(0, String.class, String.class, int.class);
            // dropArgumentsToMatch(cat, 0, bigType.parameterList(), 3):
            // cat's params start matching at index 3 of bigType's param list
            MethodHandle d0 = MethodHandles.dropArgumentsToMatch(cat, 0, bigType.parameterList(), 3);
            String r1 = (String) d0.invokeExact("m", "n", 1, "x", "y");
            if (!"xy".equals(r1)) return -1;

            // match at index 0 of bigType
            MethodHandle d1 = MethodHandles.dropArgumentsToMatch(cat, 0, bigType.parameterList(), 0);
            String r2 = (String) d1.invokeExact("m", "n", 1, "x", "y");
            if (!"mn".equals(r2)) return -2;

            return 1;
        } catch (Throwable t) { System.out.println("testDropArgumentsToMatch: " + t); return -99; }
    }

    // === From TryFinallyTest.java: testTryFinallySublist ===
    static String greetMore(String first, String second) {
        return "Hello, " + first + " and " + second;
    }
    static String exclaimMore(Throwable t, String r, String first) {
        return r + " (but " + first + " first)!";
    }

    public static int testTryFinallySublist() {
        try {
            MethodHandle mh_greetMore = lookup().findStatic(TestSlotMHOpenJDK2.class, "greetMore",
                methodType(String.class, String.class, String.class));
            MethodHandle mh_exclaimMore = lookup().findStatic(TestSlotMHOpenJDK2.class, "exclaimMore",
                methodType(String.class, Throwable.class, String.class, String.class));
            MethodHandle helloMore = MethodHandles.tryFinally(mh_greetMore, mh_exclaimMore);
            // helloMore("world", "universe"):
            //   target: greetMore("world", "universe") = "Hello, world and universe"
            //   cleanup: exclaimMore(null, "Hello, world and universe", "world")
            //          = "Hello, world and universe (but world first)!"
            String r = (String) helloMore.invoke("world", "universe");
            if (!"Hello, world and universe (but world first)!".equals(r)) return -1;
            return 1;
        } catch (Throwable t) { System.out.println("testTryFinallySublist: " + t); return -99; }
    }

    // === From LoopCombinatorTest.java: testLoopFac (raw MethodHandles.loop) ===
    static int facZero(int k) { return 0; }
    static int facInc(int i, int acc, int k) { return i + 1; }
    static int facOne(int k) { return 1; }
    static int facMult(int i, int acc, int k) { return i * acc; }
    static boolean facPred(int i, int acc, int k) { return i < k; }
    static int facFin(int i, int acc, int k) { return acc; }

    public static int testLoopFactorial() {
        try {
            MethodHandle mh_zero = lookup().findStatic(TestSlotMHOpenJDK2.class, "facZero",
                methodType(int.class, int.class));
            MethodHandle mh_inc = lookup().findStatic(TestSlotMHOpenJDK2.class, "facInc",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle mh_one = lookup().findStatic(TestSlotMHOpenJDK2.class, "facOne",
                methodType(int.class, int.class));
            MethodHandle mh_mult = lookup().findStatic(TestSlotMHOpenJDK2.class, "facMult",
                methodType(int.class, int.class, int.class, int.class));
            MethodHandle mh_pred = lookup().findStatic(TestSlotMHOpenJDK2.class, "facPred",
                methodType(boolean.class, int.class, int.class, int.class));
            MethodHandle mh_fin = lookup().findStatic(TestSlotMHOpenJDK2.class, "facFin",
                methodType(int.class, int.class, int.class, int.class));

            MethodHandle[] counterClause = new MethodHandle[]{ mh_zero, mh_inc };
            MethodHandle[] accumulatorClause = new MethodHandle[]{ mh_one, mh_mult, mh_pred, mh_fin };
            MethodHandle loop = MethodHandles.loop(counterClause, accumulatorClause);
            // loop(5) = 5! = 120
            int r = (int) loop.invoke(5);
            if (r != 120) return -1;

            // loop(0) = 0! = 1 (loop body never executes)
            int r2 = (int) loop.invoke(0);
            if (r2 != 1) return -2;

            // loop(1) = 1! = 1
            int r3 = (int) loop.invoke(1);
            if (r3 != 1) return -3;

            return 1;
        } catch (Throwable t) { System.out.println("testLoopFactorial: " + t); return -99; }
    }

    // === From JavaDocExamplesTest.java: testAsVarargsCollector ===
    public static int testAsVarargsCollector() {
        try {
            MethodHandle deepToString = publicLookup()
                .findStatic(Arrays.class, "deepToString", methodType(String.class, Object[].class));
            MethodHandle ts1 = deepToString.asVarargsCollector(Object[].class);
            // invoke with explicit array — passes through
            String r1 = (String) ts1.invoke(new Object[]{"won"});
            if (!"[won]".equals(r1)) return -1;
            // invoke with single non-array arg — gets collected
            String r2 = (String) ts1.invoke("won");
            if (!"[won]".equals(r2)) return -2;
            // invoke with wrapped array — double-wrapped
            String r3 = (String) ts1.invoke((Object) new Object[]{"won"});
            if (!"[[won]]".equals(r3)) return -3;

            // Arrays.asList is already varargs
            MethodHandle asList = publicLookup()
                .findStatic(Arrays.class, "asList", methodType(List.class, Object[].class));
            if (!asList.isVarargsCollector()) return -4;
            String r4 = asList.invoke().toString();
            if (!"[]".equals(r4)) return -5;
            String r5 = asList.invoke(1).toString();
            if (!"[1]".equals(r5)) return -6;
            String r6 = asList.invoke("two", "too").toString();
            if (!"[two, too]".equals(r6)) return -7;

            return 1;
        } catch (Throwable t) { System.out.println("testAsVarargsCollector: " + t); return -99; }
    }

    // === From JavaDocExamplesTest.java: testAsFixedArity ===
    public static int testAsFixedArity() {
        try {
            MethodHandle asListVar = publicLookup()
                .findStatic(Arrays.class, "asList", methodType(List.class, Object[].class))
                .asVarargsCollector(Object[].class);
            MethodHandle asListFix = asListVar.asFixedArity();
            // varargs: invoke(1) => wraps into Object[]{1} => [1]
            String r1 = asListVar.invoke(1).toString();
            if (!"[1]".equals(r1)) return -1;

            // fixed: invoke(Object) where Object is not Object[] => ClassCastException
            boolean caught = false;
            try { asListFix.invoke((Object)1); }
            catch (ClassCastException ex) { caught = true; }
            if (!caught) return -2;

            // varargs: invoke("two", "too") => [two, too]
            String r2 = asListVar.invoke("two", "too").toString();
            if (!"[two, too]".equals(r2)) return -3;

            // fixed: invoke with 2 args but expects Object[] => WrongMethodTypeException
            caught = false;
            try { asListFix.invoke("two", "too"); }
            catch (WrongMethodTypeException ex) { caught = true; }
            if (!caught) return -4;

            // both work with explicit array
            Object[] argv = { "three", "thee", "tee" };
            String r3 = asListVar.invoke(argv).toString();
            if (!"[three, thee, tee]".equals(r3)) return -5;
            String r4 = asListFix.invoke(argv).toString();
            if (!"[three, thee, tee]".equals(r4)) return -6;

            return 1;
        } catch (Throwable t) { System.out.println("testAsFixedArity: " + t); return -99; }
    }

    // === From JDK 17+: MethodHandles.tableSwitch ===
    static String caseZero(int i) { return "zero"; }
    static String caseOne(int i) { return "one"; }
    static String caseTwo(int i) { return "two"; }
    static String caseFallback(int i) { return "fallback(" + i + ")"; }

    public static int testTableSwitch() {
        try {
            MethodHandle mh0 = lookup().findStatic(TestSlotMHOpenJDK2.class, "caseZero",
                methodType(String.class, int.class));
            MethodHandle mh1 = lookup().findStatic(TestSlotMHOpenJDK2.class, "caseOne",
                methodType(String.class, int.class));
            MethodHandle mh2 = lookup().findStatic(TestSlotMHOpenJDK2.class, "caseTwo",
                methodType(String.class, int.class));
            MethodHandle mhFb = lookup().findStatic(TestSlotMHOpenJDK2.class, "caseFallback",
                methodType(String.class, int.class));

            MethodHandle sw = MethodHandles.tableSwitch(mhFb, mh0, mh1, mh2);
            // index 0 => caseZero
            String r0 = (String) sw.invoke(0);
            if (!"zero".equals(r0)) return -1;
            // index 1 => caseOne
            String r1 = (String) sw.invoke(1);
            if (!"one".equals(r1)) return -2;
            // index 2 => caseTwo
            String r2 = (String) sw.invoke(2);
            if (!"two".equals(r2)) return -3;
            // index < 0 => fallback
            String rn = (String) sw.invoke(-1);
            if (!"fallback(-1)".equals(rn)) return -4;
            // index >= numCases => fallback
            String r3 = (String) sw.invoke(3);
            if (!"fallback(3)".equals(r3)) return -5;
            // large index => fallback
            String r100 = (String) sw.invoke(100);
            if (!"fallback(100)".equals(r100)) return -6;

            return 1;
        } catch (Throwable t) { System.out.println("testTableSwitch: " + t); return -99; }
    }

    // === From FilterArgumentsTest.java: multi-type filter with order tracking ===
    static List<String> filterLog = new ArrayList<>();
    static String filterA(String s) { filterLog.add("A"); return s; }
    static int filterB(int v) { filterLog.add("B"); return v; }
    static char filterC(char c) { filterLog.add("C"); return c; }
    static String testTarget(String s, int i, char c) { return s + "-" + i + "-" + c; }

    public static int testFilterArgumentsMultiType() {
        try {
            MethodHandle mh_test = lookup().findStatic(TestSlotMHOpenJDK2.class, "testTarget",
                methodType(String.class, String.class, int.class, char.class));
            MethodHandle mh_fA = lookup().findStatic(TestSlotMHOpenJDK2.class, "filterA",
                methodType(String.class, String.class));
            MethodHandle mh_fB = lookup().findStatic(TestSlotMHOpenJDK2.class, "filterB",
                methodType(int.class, int.class));
            MethodHandle mh_fC = lookup().findStatic(TestSlotMHOpenJDK2.class, "filterC",
                methodType(char.class, char.class));

            // filter all three: A, B, C
            MethodHandle filtered = MethodHandles.filterArguments(mh_test, 0, mh_fA, mh_fB, mh_fC);
            filterLog.clear();
            String r = (String) filtered.invokeExact("x", 0, 'z');
            if (!"x-0-z".equals(r)) return -1;
            if (!filterLog.equals(List.of("A", "B", "C"))) return -2;

            // filter only B and C (starting at pos 1)
            MethodHandle filtered2 = MethodHandles.filterArguments(mh_test, 1, mh_fB, mh_fC);
            filterLog.clear();
            String r2 = (String) filtered2.invokeExact("x", 0, 'z');
            if (!"x-0-z".equals(r2)) return -3;
            if (!filterLog.equals(List.of("B", "C"))) return -4;

            // filter only C (starting at pos 2)
            MethodHandle filtered3 = MethodHandles.filterArguments(mh_test, 2, mh_fC);
            filterLog.clear();
            String r3 = (String) filtered3.invokeExact("x", 0, 'z');
            if (!"x-0-z".equals(r3)) return -5;
            if (!filterLog.equals(List.of("C"))) return -6;

            return 1;
        } catch (Throwable t) { System.out.println("testFilterArgumentsMultiType: " + t); return -99; }
    }

    // === From JavaDocExamplesTest: testMethodHandlesSummary — replace + asList + List.size ===
    public static int testMethodHandlesSummary() {
        try {
            MethodHandles.Lookup lk = MethodHandles.lookup();
            // String.replace(char,char) → "nanny"
            MethodType mt = MethodType.methodType(String.class, char.class, char.class);
            MethodHandle mh = lk.findVirtual(String.class, "replace", mt);
            String s = (String) mh.invokeExact("daddy", 'd', 'n');
            if (!"nanny".equals(s)) return -1;

            // weakly typed invocation (using invoke not invokeExact)
            s = (String) mh.invokeWithArguments("sappy", 'p', 'v');
            if (!"savvy".equals(s)) return -2;

            // Arrays.asList varargs
            mt = MethodType.methodType(List.class, Object[].class);
            mh = lk.findStatic(Arrays.class, "asList", mt);
            if (!mh.isVarargsCollector()) return -3;
            Object x = mh.invoke("one", "two");
            if (!"[one, two]".equals(x.toString())) return -4;

            // List.size()
            mt = MethodType.methodType(int.class);
            mh = lk.findVirtual(List.class, "size", mt);
            int i = (int) mh.invokeExact(Arrays.asList(1, 2, 3));
            if (i != 3) return -5;

            return 1;
        } catch (Throwable t) { System.out.println("testMethodHandlesSummary: " + t); return -99; }
    }

    // === From JavaDocExamplesTest: testAsTypeCornerCases ===
    public static int testAsTypeCornerCases() {
        try {
            MethodHandle i2s = publicLookup()
                .findVirtual(Integer.class, "toString", methodType(String.class));
            // unwrap: Integer → int in parameter
            i2s = i2s.asType(i2s.type().unwrap());

            // Should be able to widen byte→int
            MethodHandle i2s_byte = i2s.asType(methodType(String.class, byte.class));
            String r = (String) i2s_byte.invoke((byte) 42);
            if (!"42".equals(r)) return -1;

            // Should reject String→int
            boolean caught = false;
            try { i2s.asType(methodType(String.class, String.class)); }
            catch (WrongMethodTypeException ex) { caught = true; }
            if (!caught) return -2;

            // Generic Object path: int → Integer → Object → Integer → int
            MethodHandle i2sGen = i2s.asType(methodType(String.class, Object.class));
            String r2 = (String) i2sGen.invoke((Object) 42);
            if (!"42".equals(r2)) return -3;

            // Object path: byte → Byte → Object → Integer CCE? No, byte→int works via unboxing
            String r3 = (String) i2sGen.invoke((Object)(byte) 4);
            if (!"4".equals(r3)) return -4;

            // Object path: String → Object → Integer → CCE
            caught = false;
            try { i2sGen.invoke((Object) "asdf"); }
            catch (ClassCastException ex) { caught = true; }
            if (!caught) return -5;

            return 1;
        } catch (Throwable t) { System.out.println("testAsTypeCornerCases: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("foldAtPosition1: " + testFoldAtPosition1());
        System.out.println("foldMixedTypes: " + testFoldMixedTypes());
        System.out.println("zeroAndEmpty: " + testZeroAndEmpty());
        System.out.println("dropArgumentsToMatch: " + testDropArgumentsToMatch());
        System.out.println("tryFinallySublist: " + testTryFinallySublist());
        System.out.println("loopFactorial: " + testLoopFactorial());
        System.out.println("asVarargsCollector: " + testAsVarargsCollector());
        System.out.println("asFixedArity: " + testAsFixedArity());
        System.out.println("tableSwitch: " + testTableSwitch());
        System.out.println("filterArgumentsMultiType: " + testFilterArgumentsMultiType());
        System.out.println("methodHandlesSummary: " + testMethodHandlesSummary());
        System.out.println("asTypeCornerCases: " + testAsTypeCornerCases());
    }
}
