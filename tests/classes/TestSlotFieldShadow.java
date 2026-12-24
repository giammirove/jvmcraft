/**
 * Tests field hiding/shadowing: subclass declares a field with the same name
 * as a parent field but with a different type. The JVM must keep these as
 * separate slots. Reproduces the Minecraft dxx/dya pattern where:
 *   - Parent (dya) has field "b" of type String
 *   - Child (dxx) has field "b" of type int
 *   - Parent method f() reads its own "b" field via getfield
 *
 * From OpenJDK JLS §8.3: "If the class declares a field with a certain name,
 * then the declaration of that field is said to hide any and all accessible
 * declarations of fields with the same name in superclasses."
 * Both fields coexist at runtime — the bytecode constant pool entry determines
 * which one is accessed.
 */
public class TestSlotFieldShadow {

    // === Test 1: basic parent-child same-name field, different types ===
    static abstract class Parent {
        private final String b;

        protected Parent(String name) {
            this.b = name;
        }

        public String getB() {
            return this.b;
        }
    }

    static final class Child extends Parent {
        private final int b;

        public Child(String name, int min) {
            super(name);
            this.b = min;
        }

        public int getIntB() {
            return this.b;
        }
    }

    public static int testBasicFieldShadow() {
        Child c = new Child("hello", 42);
        // Parent's b should be "hello"
        if (!"hello".equals(c.getB())) return -1;
        // Child's b should be 42
        if (c.getIntB() != 42) return -2;
        return 1;
    }

    // === Test 2: CharSequence interface dispatch (Matcher.getTextLength pattern) ===
    static abstract class TextHolder {
        private final CharSequence text;

        protected TextHolder(CharSequence cs) {
            this.text = cs;
        }

        public int getTextLength() {
            return this.text.length();
        }

        public CharSequence getText() {
            return this.text;
        }
    }

    static final class ConcreteHolder extends TextHolder {
        private final int text;

        public ConcreteHolder(String s, int code) {
            super(s);
            this.text = code;
        }

        public int getCode() {
            return this.text;
        }
    }

    public static int testCharSequenceFieldShadow() {
        ConcreteHolder h = new ConcreteHolder("world", 7);
        // Parent's text should be the String "world"
        int len = h.getTextLength();
        if (len != 5) return -10;
        // Child's text (int) should be 7
        if (h.getCode() != 7) return -11;
        // Verify via getText() too
        if (!"world".equals(h.getText().toString())) return -12;
        return 1;
    }

    // === Test 3: multiple levels of shadowing ===
    static class Base {
        protected String val;
        Base(String v) { this.val = v; }
        public String getVal() { return this.val; }
    }

    static class Middle extends Base {
        protected int val;
        Middle(String s, int i) { super(s); this.val = i; }
        public int getIntVal() { return this.val; }
    }

    static class Leaf extends Middle {
        protected boolean val;
        Leaf(String s, int i, boolean b) { super(s, i); this.val = b; }
        public boolean getBoolVal() { return this.val; }
    }

    public static int testThreeLevelShadow() {
        Leaf leaf = new Leaf("base", 99, true);
        if (!"base".equals(leaf.getVal())) return -20;
        if (leaf.getIntVal() != 99) return -21;
        if (!leaf.getBoolVal()) return -22;
        return 1;
    }

    // === Test 4: Regex/Matcher-like pattern (exact Minecraft reproduction) ===
    static class FakePattern {
        private final String regex;
        FakePattern(String r) { this.regex = r; }
        public FakeMatcher matcher(CharSequence input) {
            return new FakeMatcher(this, input);
        }
    }

    static class FakeMatcher {
        private final FakePattern pattern;
        private final CharSequence text;
        private int pos;

        FakeMatcher(FakePattern p, CharSequence cs) {
            this.pattern = p;
            this.text = cs;
            this.pos = 0;
        }

        public int textLength() {
            return this.text.length();
        }
    }

    public static int testMatcherPattern() {
        FakePattern p = new FakePattern("[a-z]+");
        FakeMatcher m = p.matcher("testing123");
        if (m.textLength() != 10) return -30;
        return 1;
    }
}
