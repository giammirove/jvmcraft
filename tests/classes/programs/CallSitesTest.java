import java.util.function.Supplier;

/** Each invokedynamic instruction is linked by itself, also if several share a constant. */
public class CallSitesTest {
    static Supplier<Object> first() { return Object::new; }
    static Supplier<Object> second() { return Object::new; }

    public static void main(String[] args) {
        System.out.println(first() == second());
        System.out.println(first() == first());
        Supplier<Object> last = null;
        for (int i = 0; i < 20000; i++) {
            Supplier<Object> here = Object::new, there = Object::new;
            if (here == there || last != null && last != here) { System.out.println("wrong at " + i); return; }
            last = here;
        }
        System.out.println("same in a loop");
    }
}
