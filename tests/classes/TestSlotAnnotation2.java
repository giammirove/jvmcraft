import java.lang.annotation.*;
import java.lang.reflect.*;

/**
 * Advanced annotation tests — patterns used by Log4j PluginBuilder:
 * meta-annotations, annotation inheritance, Method.getDefaultValue,
 * and builder pattern with annotation-driven field injection.
 */

// Meta-annotation (annotation on an annotation)
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.ANNOTATION_TYPE)
@interface Constraint {
    String message() default "invalid";
}

// Annotation that has a meta-annotation
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@Constraint(message = "must not be null")
@interface Required {
    String value() default "";
}

// Annotation with Class type member
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.METHOD)
@interface Factory {
    Class<?> value() default Object.class;
}

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.FIELD)
@interface Attribute {
    String value() default "";
    boolean sensitive() default false;
}

public class TestSlotAnnotation2 {

    @Required
    @Attribute(value = "pattern")
    private String pattern;

    @Attribute(value = "charset")
    private String charset = "UTF-8";

    @Factory(value = TestSlotAnnotation2.class)
    public static TestSlotAnnotation2 newBuilder() {
        return new TestSlotAnnotation2();
    }

    // Test 1: Meta-annotation — read annotation on annotation
    public static int testMetaAnnotation() {
        try {
            Annotation[] anns = Required.class.getAnnotations();
            boolean foundConstraint = false;
            for (Annotation a : anns) {
                if (a instanceof Constraint) {
                    Constraint c = (Constraint) a;
                    if (!"must not be null".equals(c.message())) return -2;
                    foundConstraint = true;
                }
            }
            if (!foundConstraint) return -1;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 2: Method.getDefaultValue — used by AnnotationInvocationHandler
    public static int testMethodDefaultValue() {
        try {
            Method m = Attribute.class.getDeclaredMethod("value");
            Object def = m.getDefaultValue();
            if (def == null) return -1;
            if (!"".equals(def)) return -2;

            Method m2 = Attribute.class.getDeclaredMethod("sensitive");
            Object def2 = m2.getDefaultValue();
            if (def2 == null) return -3;
            if (!Boolean.FALSE.equals(def2)) return -4;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 3: Annotation with Class<?> member
    public static int testClassAnnotationMember() {
        try {
            Method m = TestSlotAnnotation2.class.getDeclaredMethod("newBuilder");
            Factory f = m.getAnnotation(Factory.class);
            if (f == null) return -1;
            Class<?> cls = f.value();
            if (cls != TestSlotAnnotation2.class) return -2;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 4: Find annotations on fields by type (PluginBuilder pattern)
    public static int testFindFieldsByAnnotation() {
        try {
            int requiredCount = 0;
            int attrCount = 0;
            for (Field f : TestSlotAnnotation2.class.getDeclaredFields()) {
                if (f.isAnnotationPresent(Required.class)) requiredCount++;
                if (f.isAnnotationPresent(Attribute.class)) attrCount++;
            }
            if (requiredCount != 1) return -(10 + requiredCount);
            if (attrCount != 2) return -(20 + attrCount);
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 5: Builder pattern — create instance, inject fields, validate
    public static int testBuilderPattern() {
        try {
            TestSlotAnnotation2 builder = TestSlotAnnotation2.newBuilder();
            // Simulate PluginBuilder field injection via reflection
            for (Field f : TestSlotAnnotation2.class.getDeclaredFields()) {
                Attribute attr = f.getAnnotation(Attribute.class);
                if (attr != null && !attr.value().isEmpty()) {
                    f.setAccessible(true);
                    // Simulate setting from config value
                    if ("pattern".equals(attr.value())) {
                        f.set(builder, "%d %msg%n");
                    }
                }
            }
            // Validate required fields are set
            for (Field f : TestSlotAnnotation2.class.getDeclaredFields()) {
                if (f.isAnnotationPresent(Required.class)) {
                    f.setAccessible(true);
                    Object val = f.get(builder);
                    if (val == null) return -1;  // required field is null!
                }
            }
            if (!"%d %msg%n".equals(builder.pattern)) return -2;
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    // Test 6: getAnnotationsByType (repeatable-like traversal)
    public static int testGetAnnotationsByType() {
        try {
            Field f = TestSlotAnnotation2.class.getDeclaredField("pattern");
            Annotation[] all = f.getAnnotations();
            if (all.length < 2) return -(100 + all.length);  // should have @Required + @Attribute
            return 1;
        } catch (Throwable t) {
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("testMetaAnnotation: " + testMetaAnnotation());
        System.out.println("testMethodDefaultValue: " + testMethodDefaultValue());
        System.out.println("testClassAnnotationMember: " + testClassAnnotationMember());
        System.out.println("testFindFieldsByAnnotation: " + testFindFieldsByAnnotation());
        System.out.println("testBuilderPattern: " + testBuilderPattern());
        System.out.println("testGetAnnotationsByType: " + testGetAnnotationsByType());
    }
}
