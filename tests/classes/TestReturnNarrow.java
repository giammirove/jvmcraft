import java.lang.classfile.ClassFile;
import java.lang.constant.*;
import java.lang.invoke.*;
import java.util.function.IntUnaryOperator;

/** Methods that return an int that doesn't fit the type that they declare: the caller gets
 *  what fits (InterpreterMacroAssembler::narrow). javac always casts, so the class is
 *  written here. */
public class TestReturnNarrow {
    public static void main(String[] args) throws Throwable {
        ClassDesc self = ClassDesc.of("Wide");
        ClassDesc[] types = { ConstantDescs.CD_boolean, ConstantDescs.CD_byte, ConstantDescs.CD_char,
                              ConstantDescs.CD_short, ConstantDescs.CD_int };
        byte[] bytes = ClassFile.of().build(self, c -> {
            for (ClassDesc type : types) {
                MethodTypeDesc of = MethodTypeDesc.of(type, ConstantDescs.CD_int);
                String name = "to_" + type.displayName();
                for (int sync : new int[] {0, ClassFile.ACC_SYNCHRONIZED})
                    c.withMethodBody(name + sync, of, ClassFile.ACC_STATIC | sync, b -> b.iload(0).ireturn());
                // Its caller takes the result as an int.
                c.withMethodBody("call_" + name, MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_int), ClassFile.ACC_STATIC,
                    b -> b.iload(0).invokestatic(self, name + 0, of)
                          .iload(0).invokestatic(self, name + ClassFile.ACC_SYNCHRONIZED, of)
                          .loadConstant(31).imul().iadd().ireturn());
            }
        });
        MethodHandles.Lookup lookup = MethodHandles.lookup().defineHiddenClass(bytes, true);
        int[] values = { 0, 1, 2, -1, 127, 128, 255, 256, 32767, 32768, 65535, 65536, -32769, 0x12345678, Integer.MIN_VALUE };
        for (ClassDesc type : types) {
            MethodHandle call = lookup.findStatic(lookup.lookupClass(), "call_to_" + type.displayName(),
                MethodType.methodType(int.class, int.class));
            StringBuilder line = new StringBuilder(type.displayName());
            for (int v : values) line.append(' ').append((int) call.invokeExact(v));
            long sum = 0;
            for (int i = 0; i < 200_000; i++) sum = sum * 3 + (int) call.invokeExact(i * 40503);
            System.out.println(line + " | " + sum);
        }
    }
}
