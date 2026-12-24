import com.sun.jna.*;
import com.sun.jna.ptr.*;

public class JnaStructTest {
    public static class MyStruct extends Structure {
        public int field1;
        public int field2;
        
        @Override
        protected java.util.List<String> getFieldOrder() {
            return java.util.Arrays.asList("field1", "field2");
        }
    }

    public static void main(String[] args) {
        try {
            // Test 1: Structure allocation
            System.out.println("Test1: Creating Structure...");
            MyStruct s = new MyStruct();
            System.out.println("  size=" + s.size());
            System.out.println("  pointer=" + s.getPointer());
            System.out.println("  peer=" + Pointer.nativeValue(s.getPointer()));
            
            // Test 2: Structure write
            System.out.println("Test2: Writing fields...");
            s.field1 = 42;
            s.field2 = 99;
            s.write();
            System.out.println("  wrote field1=42, field2=99");
            
            // Test 3: Read back from native memory
            System.out.println("Test3: Reading back...");
            int v1 = s.getPointer().getInt(0);
            int v2 = s.getPointer().getInt(4);
            System.out.println("  native[0]=" + v1 + " native[4]=" + v2);
            if (v1 != 42 || v2 != 99) {
                System.out.println("  MISMATCH! Structure.write() failed!");
                System.exit(1);
            }
            
            // Test 4: IntByReference
            System.out.println("Test4: IntByReference...");
            IntByReference ref = new IntByReference(123);
            System.out.println("  value=" + ref.getValue());
            System.out.println("  peer=" + Pointer.nativeValue(ref.getPointer()));
            
            // Test 5: Pass Structure to a safe native function (memset)
            System.out.println("Test5: Native call with Structure pointer...");
            Function memset = Function.getFunction("System", "memset");
            long peer = Pointer.nativeValue(s.getPointer());
            System.out.println("  peer=" + peer);
            if (peer == 0) {
                System.out.println("  FAIL: peer is 0!");
                System.exit(1);
            }
            memset.invokeVoid(new Object[]{s.getPointer(), Integer.valueOf(0), Integer.valueOf(s.size())});
            System.out.println("  memset succeeded");
            
            // Verify zeroed
            v1 = s.getPointer().getInt(0);
            System.out.println("  after memset: native[0]=" + v1);
            
            System.out.println("OK");
        } catch (Throwable t) {
            System.out.println("FAIL: " + t.getClass().getName() + ": " + t.getMessage());
            t.printStackTrace(System.out);
        }
    }
}
