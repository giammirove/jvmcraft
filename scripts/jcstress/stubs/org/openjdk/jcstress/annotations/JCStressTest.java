package org.openjdk.jcstress.annotations;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME) @Target(ElementType.TYPE)
public @interface JCStressTest { Mode value() default Mode.Continuous; }
