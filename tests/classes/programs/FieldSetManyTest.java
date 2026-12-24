import java.lang.reflect.*;

/**
 * Tests many Field.set calls to trigger LambdaForm compilation.
 * In HotSpot, forms get compiled after ~30 uses. If the compiled
 * form has a bug, it would manifest here.
 */
public class FieldSetManyTest {
    private String f1, f2, f3, f4, f5, f6, f7, f8, f9, f10;
    private String f11, f12, f13, f14, f15, f16, f17, f18, f19, f20;
    private int i1, i2, i3, i4, i5;
    private boolean b1, b2, b3;
    private Object o1, o2, o3;

    public static void main(String[] args) throws Exception {
        FieldSetManyTest obj = new FieldSetManyTest();
        Field[] fields = FieldSetManyTest.class.getDeclaredFields();

        // Set fields multiple times to trigger form compilation
        for (int round = 0; round < 3; round++) {
            for (Field f : fields) {
                f.setAccessible(true);
                Class<?> type = f.getType();
                if (type == String.class) {
                    f.set(obj, "val_" + f.getName() + "_" + round);
                } else if (type == int.class) {
                    f.set(obj, round * 10);
                } else if (type == boolean.class) {
                    f.set(obj, round % 2 == 0);
                } else if (type == Object.class) {
                    f.set(obj, "obj_" + round);
                }
            }
        }

        System.out.println("f1: " + obj.f1);
        System.out.println("f20: " + obj.f20);
        System.out.println("i1: " + obj.i1);
        System.out.println("b1: " + obj.b1);
        System.out.println("o1: " + obj.o1);
        System.out.println("OK");
    }
}
