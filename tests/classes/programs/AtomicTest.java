import java.util.concurrent.atomic.*;
import java.util.function.Supplier;

public class AtomicTest {
    // Simulates Log4j2's LazyUtil$SafeLazy pattern
    static class Lazy<T> {
        private volatile Object value; // UNINITIALIZED or the actual value
        private static final Object UNINITIALIZED = new Object();
        private static final AtomicReferenceFieldUpdater<Lazy, Object> UPDATER =
            AtomicReferenceFieldUpdater.newUpdater(Lazy.class, Object.class, "value");
        private final Supplier<T> supplier;
        
        Lazy(Supplier<T> supplier) {
            this.value = UNINITIALIZED;
            this.supplier = supplier;
        }
        
        @SuppressWarnings("unchecked")
        T get() {
            Object v = value;
            if (v != UNINITIALIZED) return (T) v;
            T newValue = supplier.get();
            if (UPDATER.compareAndSet(this, UNINITIALIZED, newValue)) {
                return newValue;
            }
            return (T) value;
        }
    }
    
    public static void main(String[] args) {
        Lazy<String> lazy = new Lazy<>(() -> "computed!");
        System.out.println("value: " + lazy.get());
        System.out.println("again: " + lazy.get());
        
        Lazy<Integer> lazy2 = new Lazy<>(() -> 42);
        System.out.println("int: " + lazy2.get());
        
        System.out.println("OK");
    }
}
