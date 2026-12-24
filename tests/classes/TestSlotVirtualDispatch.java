/**
 * Tests invokevirtual dispatch patterns that match the Minecraft crash:
 * - Final method in abstract parent class called on subclass instance
 * - Static field holding subclass instance, dispatching parent's final method
 * - Method resolution through inheritance chain
 * - clinit ordering with cross-class static field reads
 */
public class TestSlotVirtualDispatch {

    // === Pattern 1: final method in abstract parent ===
    static abstract class AbstractFluid {
        private Object cached;

        public AbstractFluid() {
            this.cached = "initialized";
        }

        public final Object getCached() {
            return this.cached;
        }

        public abstract String getType();
    }

    static class EmptyFluid extends AbstractFluid {
        public String getType() { return "empty"; }
    }

    static class WaterFluid extends AbstractFluid {
        public String getType() { return "water"; }
    }

    // === Pattern 2: static registry with clinit ordering ===
    static class FluidRegistry {
        public static final AbstractFluid EMPTY = new EmptyFluid();
        public static final AbstractFluid WATER = new WaterFluid();
    }

    // === Pattern 3: consumer reads static field and calls final method ===
    static class FluidConsumer {
        private final Object props;

        public FluidConsumer() {
            // This is the pattern from dwx$a.<init> pc=11:
            // reads a static field (FluidRegistry.EMPTY) and calls getCached() on it
            this.props = FluidRegistry.EMPTY.getCached();
        }

        public Object getProps() { return props; }
    }

    // Test final method dispatch on abstract parent via subclass
    public static int testFinalMethodOnSubclass() {
        AbstractFluid f = new EmptyFluid();
        Object result = f.getCached();
        if (result == null) return -1;
        if (!"initialized".equals(result)) return -2;
        return 1;
    }

    // Test final method dispatch via static field
    public static int testFinalMethodViaStaticField() {
        Object result = FluidRegistry.EMPTY.getCached();
        if (result == null) return -1;
        if (!"initialized".equals(result)) return -2;
        // Also test the other static
        Object r2 = FluidRegistry.WATER.getCached();
        if (r2 == null) return -3;
        return 1;
    }

    // Test abstract method dispatch
    public static int testAbstractMethodDispatch() {
        AbstractFluid f1 = FluidRegistry.EMPTY;
        AbstractFluid f2 = FluidRegistry.WATER;
        if (!"empty".equals(f1.getType())) return -1;
        if (!"water".equals(f2.getType())) return -2;
        return 1;
    }

    // Test the full pattern: object created during clinit, consumer reads in its init
    public static int testClinitCrossClassRead() {
        FluidConsumer consumer = new FluidConsumer();
        Object props = consumer.getProps();
        if (props == null) return -1;
        if (!"initialized".equals(props)) return -2;
        return 1;
    }

    // Test interface method with abstract class implementing it
    interface Named {
        String getName();
        default int getNameLength() { return getName().length(); }
    }

    static abstract class AbstractNamed implements Named {
        private final String name;
        AbstractNamed(String name) { this.name = name; }
        public final String getName() { return this.name; }
    }

    static class ConcreteNamed extends AbstractNamed {
        ConcreteNamed(String name) { super(name); }
    }

    public static int testInterfaceWithFinalImpl() {
        Named n = new ConcreteNamed("hello");
        if (!"hello".equals(n.getName())) return -1;
        if (n.getNameLength() != 5) return -2;
        return 1;
    }

    // Test deep inheritance with method override at various levels
    static abstract class A {
        public int value() { return 1; }
        public final int id() { return 42; }
    }
    static abstract class B extends A {
        public int value() { return 2; }
    }
    static class C extends B {
        public int value() { return 3; }
    }
    static class D extends B {} // inherits B.value()

    public static int testDeepInheritanceDispatch() {
        A obj1 = new C();
        A obj2 = new D();
        if (obj1.value() != 3) return -1;
        if (obj2.value() != 2) return -2;
        if (obj1.id() != 42) return -3;
        if (obj2.id() != 42) return -4;
        return 1;
    }

    public static void main(String[] args) {
        System.out.println("testFinalMethodOnSubclass: " + testFinalMethodOnSubclass());
        System.out.println("testFinalMethodViaStaticField: " + testFinalMethodViaStaticField());
        System.out.println("testAbstractMethodDispatch: " + testAbstractMethodDispatch());
        System.out.println("testClinitCrossClassRead: " + testClinitCrossClassRead());
        System.out.println("testInterfaceWithFinalImpl: " + testInterfaceWithFinalImpl());
        System.out.println("testDeepInheritanceDispatch: " + testDeepInheritanceDispatch());
    }
}
