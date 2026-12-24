/**
 * Tightest possible concat bench. Just `"key" + i` in a loop. Used to
 * measure the LambdaForm/StringConcatFactory dispatch overhead.
 */
public class BenchConcatOnly {
    public static void main(String[] args) {
        // Single concat outside the timed region — first-call linkage
        // (StringConcatFactory.makeConcatWithConstants invocation) happens
        // here, not in the hot loop.
        String warmup = "key" + 0;
        if (warmup.length() < 0) System.out.println(warmup); // prevent DCE

        long t0 = System.currentTimeMillis();
        long h = 0;
        for (int i = 0; i < 50000; i++) {
            String s = "key" + i;
            h += s.length();
        }
        long t1 = System.currentTimeMillis();
        System.out.println("concat_50K: " + (t1 - t0) + " ms (h=" + h + ")");
    }
}
