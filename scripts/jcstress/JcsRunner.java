import org.openjdk.jcstress.annotations.*;
import java.lang.reflect.*;
import java.util.*;

/**
 * Thin reflective driver for the real jcstress sample corpus (no jcstress-core).
 * Handles N @Actor methods (each on its own thread, optional Result param), an
 * optional @Arbiter (after all actors join), and NESTED @JCStressTest classes
 * (each sample file wraps several). Not oracle-diffed — FAIL only on FORBIDDEN
 * outcome / HANG / CRASH.
 */
public class JcsRunner {
    public static int totalOk=0, totalFail=0, totalSkip=0;

    public static void main(String[] a) throws Exception {
        String top = a[0];
        int iters = a.length > 1 ? Integer.parseInt(a[1]) : 100000;
        Class<?> t = Class.forName(top);
        List<Class<?>> tests = new ArrayList<>();
        collect(t, tests);
        if (tests.isEmpty()) { System.out.println("[JCS] "+top+" : SKIP (no @JCStressTest)"); return; }
        for (Class<?> tc : tests) runOne(tc, iters);
        System.out.println("[JCSSUM] "+top+" : ok="+totalOk+" fail="+totalFail+" skip="+totalSkip);
        // Don't System.exit — allows in-process test harness (cargo test) to
        // inspect totalFail without killing the process. The standalone CLI
        // binary checks the printed output for FAIL.
        if (totalFail > 0) throw new RuntimeException("jcstress FAIL: "+totalFail+" tests failed");
    }

    static void collect(Class<?> c, List<Class<?>> out) {
        if (c.isAnnotationPresent(JCStressTest.class)) out.add(c);
        for (Class<?> n : c.getDeclaredClasses()) collect(n, out);
    }

    static void runOne(Class<?> tc, int iters) throws Exception {
        String name = tc.getName();
        List<Method> actors = new ArrayList<>();
        Method arbiter = null; boolean signal = false;
        for (Method m : tc.getDeclaredMethods()) {
            if (m.isAnnotationPresent(Actor.class)) actors.add(m);
            else if (m.isAnnotationPresent(Arbiter.class)) arbiter = m;
            else if (m.isAnnotationPresent(Signal.class)) signal = true;
        }
        actors.sort(Comparator.comparing(Method::getName));
        if (signal) { System.out.println("[JCS] "+name+" : SKIP (@Signal)"); totalSkip++; return; }
        if (actors.isEmpty()) { System.out.println("[JCS] "+name+" : SKIP (no @Actor)"); totalSkip++; return; }
        // Detect external @State: actors have 2 params (state, result) where the
        // first param's class has @State. If so, the test class is just a holder;
        // state is allocated separately per iteration.
        boolean externalState = false;
        Class<?> extStateCls = null;
        for (Method m : actors) {
            if (m.getParameterCount() == 2 && m.getParameterTypes()[0].isAnnotationPresent(State.class)) {
                externalState = true;
                extStateCls = m.getParameterTypes()[0];
                break;
            }
        }
        // Skip genuinely unhandled shapes (>2 params, or 2 params without @State first)
        for (Method m : actors) {
            int pc = m.getParameterCount();
            if (pc > 2) { System.out.println("[JCS] "+name+" : SKIP (actor "+pc+" params)"); totalSkip++; return; }
            if (pc == 2 && !externalState) { System.out.println("[JCS] "+name+" : SKIP (2-param actor, no @State)"); totalSkip++; return; }
        }
        // Resolve result class from actors or arbiter. In external-state mode,
        // the result is the 2nd param of a 2-param actor, OR the param of a 1-param
        // actor IF that param is NOT the state class (actor2(S s) has no result).
        Class<?> resultCls = null;
        for (Method m : actors) {
            if (externalState && m.getParameterCount()==2) { resultCls = m.getParameterTypes()[1]; break; }
            else if (m.getParameterCount()==1) {
                Class<?> p = m.getParameterTypes()[0];
                if (!externalState || !p.getName().equals(extStateCls.getName()))
                    resultCls = p;
            }
        }
        if (resultCls == null && arbiter != null) {
            int apc = arbiter.getParameterCount();
            if (externalState && apc==2) resultCls = arbiter.getParameterTypes()[1];
            else if (apc==1) resultCls = arbiter.getParameterTypes()[0];
        }
        if (resultCls == null) { System.out.println("[JCS] "+name+" : SKIP (no Result param)"); totalSkip++; return; }
        for (Method m : actors) m.setAccessible(true);
        if (arbiter != null) arbiter.setAccessible(true);
        final Method arb = arbiter;
        // Constructors: test class (holder/receiver), external state (if any), result
        Constructor<?> tcCtor, stateCtor, resCtor;
        try { tcCtor = tc.getDeclaredConstructor(); resCtor = resultCls.getDeclaredConstructor(); }
        catch (NoSuchMethodException e) { System.out.println("[JCS] "+name+" : SKIP (no no-arg ctor)"); totalSkip++; return; }
        tcCtor.setAccessible(true); resCtor.setAccessible(true);
        if (externalState) {
            try { stateCtor = extStateCls.getDeclaredConstructor(); stateCtor.setAccessible(true); }
            catch (NoSuchMethodException e) { System.out.println("[JCS] "+name+" : SKIP (no @State ctor)"); totalSkip++; return; }
        } else { stateCtor = tcCtor; }
        // Outcome expectations
        Map<String,Expect> exp = new HashMap<>(); Expect deflt = Expect.UNKNOWN;
        Class<?> metaSrc = tc; JCStressMeta meta = tc.getAnnotation(JCStressMeta.class);
        if (meta != null) metaSrc = meta.value();
        for (Outcome o : metaSrc.getAnnotationsByType(Outcome.class)) {
            if (o.id().length == 0) deflt = o.expect();
            for (String id : o.id()) exp.put(id, o.expect());
        }
        Map<String,long[]> hist = new HashMap<>();
        boolean forbidden=false, hung=false; Throwable crash=null;
        final boolean extSt = externalState;
        for (int i=0;i<iters && !forbidden && !hung && crash==null;i++){
            final Object receiver, state, res;
            try {
                receiver = tcCtor.newInstance();
                state = extSt ? stateCtor.newInstance() : receiver;
                res = resCtor.newInstance();
            } catch (Throwable e){ crash=e; break; }
            final Throwable[] err = new Throwable[actors.size()];
            Thread[] th = new Thread[actors.size()];
            for (int k=0;k<actors.size();k++){
                final Method m = actors.get(k); final int ki = k;
                final Object st = state; final Object r = res;
                th[k] = new Thread(()->{
                    try {
                        int pc = m.getParameterCount();
                        if (extSt && pc==2) m.invoke(receiver, st, r);
                        else if (extSt && pc==1) {
                            Class<?> pt = m.getParameterTypes()[0];
                            if (pt.getName().equals(st.getClass().getName()))
                                m.invoke(receiver, st);
                            else
                                m.invoke(receiver, r);
                        } else if (pc==1) m.invoke(receiver, r);
                        else m.invoke(receiver);
                    } catch(Throwable e){ err[ki]=e; }
                });
            }
            for (Thread x: th) x.start();
            for (Thread x: th){ x.join(5000); if(x.isAlive()) hung=true; }
            if(hung) break;
            for (Throwable e: err) if(e!=null){ crash=e; break; }
            if(crash!=null) break;
            if(arb != null){
                try {
                    int apc = arb.getParameterCount();
                    if (extSt && apc==2) arb.invoke(receiver, state, res);
                    else if (apc==1) arb.invoke(receiver, res);
                    else arb.invoke(receiver);
                } catch(Throwable e){ crash=e; break; }
            }
            String id = res.toString();
            Expect e = exp.getOrDefault(id, deflt);
            hist.computeIfAbsent(id,k->new long[]{0,e.ordinal()})[0]++;
            if(e==Expect.FORBIDDEN) forbidden=true;
        }
        boolean ok = !forbidden && !hung && crash==null;
        System.out.println("[JCS] "+name+" : "+(ok?"OK":"FAIL"));
        if(!ok){
            for(Map.Entry<String,long[]> en: hist.entrySet())
                System.out.println("   "+en.getKey()+" : "+en.getValue()[0]+" ["+Expect.values()[(int)en.getValue()[1]]+"]");
            if(hung) System.out.println("   *** HANG ***");
            if(crash!=null) { System.out.println("   *** CRASH: "+crash+(crash.getCause()!=null?" caused by: "+crash.getCause():"")+(" ***")); }
        }
        if(ok) totalOk++; else totalFail++;
    }
}
