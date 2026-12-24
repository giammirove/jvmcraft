/**
 * Isolate heap allocation cost. No virtual dispatch, no HashMap, just new + field write.
 */
public class BenchAlloc {

    static class Tiny { int x; }
    static class Small { int a, b, c, d; }
    static class WithRef { Object ref; int val; }

    public static void main(String[] args) {
        long t0, t1;

        // 1. Allocate empty objects (smallest possible)
        t0 = System.currentTimeMillis();
        Object[] arr = new Object[100000];
        for (int i = 0; i < 100000; i++) {
            arr[i] = new Object();
        }
        t1 = System.currentTimeMillis();
        System.out.println("new_Object_100K:  " + (t1 - t0) + " ms");

        // 2. Allocate with 1 int field
        t0 = System.currentTimeMillis();
        Tiny[] ts = new Tiny[100000];
        for (int i = 0; i < 100000; i++) {
            Tiny t = new Tiny();
            t.x = i;
            ts[i] = t;
        }
        t1 = System.currentTimeMillis();
        System.out.println("new_Tiny_100K:    " + (t1 - t0) + " ms");

        // 3. Allocate with 4 int fields
        t0 = System.currentTimeMillis();
        Small[] ss = new Small[100000];
        for (int i = 0; i < 100000; i++) {
            Small s = new Small();
            s.a = i; s.b = i+1; s.c = i+2; s.d = i+3;
            ss[i] = s;
        }
        t1 = System.currentTimeMillis();
        System.out.println("new_Small_100K:   " + (t1 - t0) + " ms");

        // 4. Allocate array of ints
        t0 = System.currentTimeMillis();
        for (int i = 0; i < 100000; i++) {
            arr[i] = new int[10];
        }
        t1 = System.currentTimeMillis();
        System.out.println("new_int10_100K:   " + (t1 - t0) + " ms");

        // 5. Integer.valueOf (autoboxing) — tests cached vs uncached
        t0 = System.currentTimeMillis();
        Integer[] ints = new Integer[100000];
        for (int i = 0; i < 100000; i++) {
            ints[i] = Integer.valueOf(i);
        }
        t1 = System.currentTimeMillis();
        System.out.println("valueOf_100K:     " + (t1 - t0) + " ms");

        // 6. Just invokespecial <init> cost (pre-allocated, call constructor pattern)
        t0 = System.currentTimeMillis();
        for (int i = 0; i < 100000; i++) {
            arr[i] = new Tiny();
        }
        t1 = System.currentTimeMillis();
        System.out.println("new+init_100K:    " + (t1 - t0) + " ms");

        System.out.println("DONE");
    }
}
