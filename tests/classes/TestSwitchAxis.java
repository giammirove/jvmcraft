/**
 * Standalone enum, compiled separately so javac's switch-on-enum path
 * inside TestSwitchOnEnum cannot inline ordinal() into a direct
 * tableswitch — instead it must emit the synthetic $1$SwitchMap class
 * (the shape that triggers the Minecraft NPE).
 */
public enum TestSwitchAxis {
    X(0, TestSwitchTag.A),
    Y(1, TestSwitchTag.B),
    Z(2, TestSwitchTag.C);

    private final int idx;
    private final TestSwitchTag tag;

    TestSwitchAxis(int idx, TestSwitchTag tag) {
        this.idx = idx;
        this.tag = tag;
    }

    public int idx() { return idx; }

    /**
     * Plays the role of Direction.getAxis() — returns the reference-typed
     * enum constant captured at construction time. If our JVM drops enum
     * constructor reference args, this returns null and the switch in
     * the caller NPEs identically to Minecraft's fbd.a:42.
     */
    public TestSwitchTag tag() { return tag; }
}
