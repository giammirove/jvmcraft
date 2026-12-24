package org.openjdk.jcstress.annotations;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME) @Target(ElementType.TYPE)
@Repeatable(Outcome.Outcomes.class)
public @interface Outcome {
    String[] id() default {};
    Expect expect();
    String desc() default "";
    @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.TYPE)
    public @interface Outcomes { Outcome[] value(); }
}
