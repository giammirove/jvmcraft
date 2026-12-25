import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.util.function.IntSupplier;

/** Nests whose host isn't loaded yet, in classes that the boot loader doesn't have. */
public class TestNestHost {
    @Retention(RetentionPolicy.RUNTIME) @interface Mark { int value() default 0; }

    record Marked(@Mark(1) int first, @Mark(2) String second) {
        @Mark(3) Marked { }
    }

    public static int lambdaOfMember() {
        return FirstHost.Member.supplier(41).getAsInt() == 42 ? 1 : 0;
    }

    public static int hostOfMember() {
        Class<?> member = SecondHost.Member.class;
        return member.getNestHost().getName().equals("SecondHost") && member.isNestmateOf(SecondHost.Other.class)
            && !member.isNestmateOf(TestNestHost.class) && member.getNestHost().getNestMembers().length == 3 ? 1 : 0;
    }

    public static int privateOfMember() throws Exception {
        var field = ThirdHost.Member.class.getDeclaredField("secret");
        return ThirdHost.Other.read(field) == 7 ? 1 : 0;
    }

    public static int annotationsOfConstructor() throws Exception {
        var constructor = Marked.class.getDeclaredConstructor(int.class, String.class);
        var parameters = constructor.getParameterAnnotations();
        return constructor.getAnnotation(Mark.class).value() == 3 && ((Mark) parameters[0][0]).value() == 1
            && ((Mark) parameters[1][0]).value() == 2 ? 1 : 0;
    }

    public static int annotationsOfComponents() {
        var components = Marked.class.getRecordComponents();
        return components[0].getAnnotation(Mark.class).value() == 1 && components[1].getAnnotation(Mark.class).value() == 2 ? 1 : 0;
    }
}

class FirstHost {
    static class Member {
        static IntSupplier supplier(int base) { return () -> base + 1; }
    }
}

class SecondHost {
    static class Member { }
    static class Other { }
}

class ThirdHost {
    static class Member { private static int secret = 7; }
    static class Other {
        static int read(java.lang.reflect.Field field) throws Exception { return field.getInt(null); }
    }
}
