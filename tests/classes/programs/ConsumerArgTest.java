import java.util.function.Consumer;

public class ConsumerArgTest {
    interface CodeBuilder { String name(); }
    interface MethodInfo {}
    
    static class DirectCodeBuilder implements CodeBuilder {
        public String name() { return "DirectCodeBuilder"; }
        
        // Static factory like DirectCodeBuilder.build
        static String build(MethodInfo mi, Consumer<? super CodeBuilder> handler) {
            DirectCodeBuilder dcb = new DirectCodeBuilder();
            handler.accept(dcb);
            return "done";
        }
    }
    
    static class DirectMethodBuilder implements MethodInfo {
        void withCode(Consumer<? super CodeBuilder> handler) {
            // Calls static build, passing this as MethodInfo and the handler
            DirectCodeBuilder.build(this, handler);
        }
    }

    public static void main(String[] args) {
        DirectMethodBuilder mb = new DirectMethodBuilder();
        mb.withCode(cb -> {
            System.out.println("type: " + cb.getClass().getName());
            if (cb instanceof CodeBuilder) {
                System.out.println("name: " + ((CodeBuilder)cb).name());
            } else {
                System.out.println("WRONG TYPE!");
            }
        });
        System.out.println("OK");
    }
}
