import java.util.function.Consumer;

public class MethodResolveTest {
    interface CodeBuilder { void emit(); }
    interface MethodBuilder { void build(); }

    static class Builder implements MethodBuilder {
        public void build() {}

        // Two methods with same erased type: Consumer
        public Builder run(Consumer<? super MethodBuilder> c) {
            c.accept(this);
            return this;
        }

        public Builder withCode(Consumer<? super CodeBuilder> c) {
            // Should create a CodeBuilder and pass it
            CodeBuilder cb = () -> {};
            c.accept(cb);
            return this;
        }
    }

    public static void main(String[] args) {
        Builder b = new Builder();
        // This should call withCode, not run
        b.withCode(cb -> {
            System.out.println("Got: " + cb.getClass().getName());
            cb.emit();
        });
        System.out.println("OK");
    }
}
