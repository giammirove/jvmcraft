/**
 * Leaf enum used as the *reference-typed* instance field of TestSwitchAxis.
 *
 * Minecraft's bug shape:
 *   Direction (an enum) carries a `private final Axis axis;` reference field;
 *   `direction.getAxis()` returns it; the caller then `switch (axis)`s on it.
 *   If our JVM drops the constructor argument when populating the enum
 *   constant's instance field, `getAxis()` returns null → switch NPEs.
 *
 * TestSwitchTag plays the role of `Axis` in that chain.
 */
public enum TestSwitchTag {
    A,
    B,
    C
}
