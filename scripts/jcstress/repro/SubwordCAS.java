import java.lang.invoke.*;
public class SubwordCAS {
    byte bfield = 5;
    short sfield = 100;
    static final VarHandle VB, VS;
    static { try {
        VB = MethodHandles.lookup().findVarHandle(SubwordCAS.class, "bfield", byte.class);
        VS = MethodHandles.lookup().findVarHandle(SubwordCAS.class, "sfield", short.class);
    } catch (Exception e) { throw new RuntimeException(e); } }
    public static void main(String[] a) {
        SubwordCAS o = new SubwordCAS();
        // byte CAS
        boolean r1 = VB.compareAndSet(o, (byte)5, (byte)7);       // should succeed
        boolean r2 = VB.compareAndSet(o, (byte)5, (byte)9);       // should fail (now 7)
        byte ex   = (byte) VB.compareAndExchange(o, (byte)7, (byte)11); // returns 7, sets 11
        // short CAS
        boolean r3 = VS.compareAndSet(o, (short)100, (short)200);
        short sx  = (short) VS.compareAndExchange(o, (short)200, (short)300);
        System.out.println("r1="+r1+" r2="+r2+" bfield="+o.bfield+" ex="+ex);
        System.out.println("r3="+r3+" sfield="+o.sfield+" sx="+sx);
        System.out.println((r1&&!r2&&o.bfield==11&&ex==7&&r3&&o.sfield==300&&sx==200)?"PASS":"FAIL");
    }
}
