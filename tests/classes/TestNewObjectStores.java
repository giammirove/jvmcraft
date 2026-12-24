import java.util.HashMap;

/** References stored into objects that were just made, which need no card, and into those that weren't. */
public class TestNewObjectStores {
    static class Node {
        Object value; Node next, other;
        Node(Object value, Node next) { this.value = value; this.next = next; }
    }
    static Object[] kept;

    static Node list(int n) { Node head = null; for (int i = 0; i < n; i++) head = new Node("v" + i, head); return head; }
    /** Something is allocated between the object and the store. */
    static Node late(Node old, int i) { Node n = new Node(null, old); Object[] values = { i, new int[] { i } }; n.value = values; n.other = new Node(values[0], n); return n; }
    /** A call that can collect is on one of the ways. */
    static Node maybe(int i, boolean call) { Node n = new Node(i, null); if (call) churn(20); n.other = new Node(new int[] { i }, n); return n; }
    static Node inLoop(int n) { Node all = new Node("all", null); for (int i = 0; i < n; i++) { Node x = new Node(new int[] { i }, all.next); all.next = x; if ((i & 63) == 0) churn(5); } return all; }
    static void churn(int n) { for (int i = 0; i < n; i++) kept[i % kept.length] = new byte[64 + i]; }
    static Object[] array(int length, int step) { Object[] a = new Object[length]; for (int i = 0; i < length; i += step) a[i] = new int[] { i }; return a; }
    static Object[][] literal(int i) { return new Object[][] { { i, "a" + i }, { new int[] { i } }, null }; }

    static long sum(Object o) {
        if (o instanceof Integer i) return i;
        if (o instanceof int[] a) return a[0];
        if (o instanceof String s) return s.hashCode();
        if (o instanceof Object[] a) { long r = a.length; for (Object x : a) r = r * 31 + sum(x); return r; }
        return 7;
    }
    static long sum(Node n) { long r = 0; for (; n != null; n = n.next) { r = r * 31 + sum(n.value); if (n.other != null) r += sum(n.other.value); } return r; }

    public static void main(String[] args) {
        kept = new Object[97];
        long r = 0;
        Node old = null;
        for (int k = 0; k < 400; k++) {
            r = r * 31 + sum(list(30));
            old = late(old, k);
            if (k % 50 == 49) { r += sum(old); old = null; }
            r += sum(maybe(k, k % 3 == 0)) + sum(inLoop(130)) + sum(literal(k));
            r += sum(array(100 + k, 1));
        }
        System.out.println(r);
        HashMap<Integer, Object> map = new HashMap<>();
        for (int i = 0; i < 20000; i++) map.put(i, new int[] { i });
        for (int i = 0; i < 20000; i++) r += sum(map.get(i));
        System.out.println(r);
        // Large enough for the old generation.
        for (int k = 0; k < 6; k++) { Object[] large = array(3_000_000, 997); churn(2000); r += sum(large); }
        System.out.println(r);
    }
}
