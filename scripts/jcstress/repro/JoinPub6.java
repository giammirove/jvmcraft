import java.lang.reflect.*;
import java.lang.invoke.*;
public class JoinPub6 {
    public static class Res { public boolean r1, r2; public volatile boolean c1, c2; }
    public static class ByteCAS {
        static final VarHandle VH_A, VH_B;
        static {
            try {
                VH_A = MethodHandles.lookup().findVarHandle(ByteCAS.class, "a", boolean.class);
                VH_B = MethodHandles.lookup().findVarHandle(ByteCAS.class, "b", boolean.class);
            } catch (Exception e) { throw new RuntimeException(e); }
        }
        boolean a, b;
        public void cas1(Res r) { boolean v = VH_A.compareAndSet(this, false, true); r.r1 = v; r.c1 = true; }
        public void cas2(Res r) { boolean v = VH_B.compareAndSet(this, false, true); r.r2 = v; r.c2 = true; }
    }
    public static void main(String[] args) throws Exception {
        int iters = args.length > 0 ? Integer.parseInt(args[0]) : 100000;
        Method m1 = ByteCAS.class.getMethod("cas1", Res.class);
        Method m2 = ByteCAS.class.getMethod("cas2", Res.class);
        int lost = 0;
        for (int i = 0; i < iters; i++) {
            final ByteCAS s = new ByteCAS();
            final Res r = new Res();
            Thread t1 = new Thread(() -> { try { m1.invoke(s, r); } catch(Throwable e){} });
            Thread t2 = new Thread(() -> { try { m2.invoke(s, r); } catch(Throwable e){} });
            t1.start(); t2.start();
            t1.join(5000); t2.join(5000);
            String id = ""+r.r1+", "+r.r2;
            if (!id.equals("true, true")) {
                // Spin up to ~1s to see if the "lost" write shows up LATER
                // (=> premature join). If it never appears => true lost write.
                boolean appeared = false;
                for (int k=0;k<100000000 && !appeared;k++){ if (r.c1 && r.c2 && r.r1 && r.r2) appeared=true; }
                lost++;
                if (lost<=10) System.out.println("LOST iter "+i+" id="+id+" appearedAfterSpin="+appeared+
                    " nowId="+r.r1+", "+r.r2+" c1="+r.c1+" c2="+r.c2+" alive1="+t1.isAlive()+" alive2="+t2.isAlive());
            }
        }
        System.out.println("lost="+lost+" / "+iters);
    }
}
