import java.lang.reflect.*;
import java.lang.invoke.*;
public class JoinPub4 {
    public static class Res { public boolean r1, r2; }
    public static class ByteCAS {
        static final VarHandle VH_A, VH_B;
        static {
            try {
                VH_A = MethodHandles.lookup().findVarHandle(ByteCAS.class, "a", boolean.class);
                VH_B = MethodHandles.lookup().findVarHandle(ByteCAS.class, "b", boolean.class);
            } catch (Exception e) { throw new RuntimeException(e); }
        }
        boolean a, b;
        public void cas1(Res r) { r.r1 = VH_A.compareAndSet(this, false, true); }
        public void cas2(Res r) { r.r2 = VH_B.compareAndSet(this, false, true); }
    }
    public static void main(String[] args) throws Exception {
        int iters = args.length > 0 ? Integer.parseInt(args[0]) : 100000;
        Method m1 = ByteCAS.class.getMethod("cas1", Res.class);
        Method m2 = ByteCAS.class.getMethod("cas2", Res.class);
        int lost = 0;
        for (int i = 0; i < iters; i++) {
            final ByteCAS s = new ByteCAS();
            final Res r = new Res();
            Thread[] th = new Thread[2];
            th[0] = new Thread(() -> { try { m1.invoke(s, r); } catch(Throwable e){} });
            th[1] = new Thread(() -> { try { m2.invoke(s, r); } catch(Throwable e){} });
            for (Thread t: th) t.start();
            for (Thread t: th) { t.join(5000); }
            String id = ""+r.r1+", "+r.r2;
            if (!id.equals("true, true")) { lost++; if (lost<=8) System.out.println("LOST iter "+i+" id="+id); }
        }
        System.out.println("lost="+lost+" / "+iters);
    }
}
