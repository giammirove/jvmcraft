import java.util.function.Supplier;

// The bug: during LambdaMetafactory.metafactory bootstrap for one invokedynamic,
// class loading triggers ANOTHER class's <clinit> which has its own invokedynamic
// (constructor ref). The nested invokedynamic's result gets pushed to wrong frame.
public class NestedIndyTest {
    public static void main(String[] args) {
        System.out.println("before");
        // This invokedynamic's bootstrap triggers CtorRefClass loading
        Supplier<String> s = CtorRefClass::getValue;
        System.out.println("supplier: " + (s != null ? "ok" : "null"));
        System.out.println("result: " + s.get());
    }
}

class CtorRefClass {
    // This <clinit> has a constructor method reference (invokedynamic)
    static Supplier<StringBuilder> sbSupplier = StringBuilder::new;
    
    static String getValue() {
        return "value=" + sbSupplier.get().append("test").toString();
    }
}
