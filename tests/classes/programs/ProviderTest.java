import java.util.*;
import java.util.stream.*;
import java.util.function.*;

public class ProviderTest {
    interface MyProvider { String getName(); int getPriority(); }
    
    static class ProvA implements MyProvider {
        public String getName() { return "A"; }
        public int getPriority() { return 10; }
    }
    
    public static void main(String[] args) {
        List<MyProvider> providers = new ArrayList<>();
        providers.add(new ProvA());
        
        // Filter + sorted by priority (like ProviderUtil.selectProvider)
        Optional<MyProvider> best = providers.stream()
            .filter(p -> p.getPriority() > 0)
            .sorted(Comparator.comparing(MyProvider::getPriority))
            .findFirst();
        
        System.out.println("best: " + best.map(MyProvider::getName).orElse("none"));
        System.out.println("OK");
    }
}
