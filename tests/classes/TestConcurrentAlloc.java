/**
 * Stress test: multiple threads allocating and reading objects concurrently.
 * Each thread allocates objects, stores refs in an array, then verifies
 * the refs still point to the correct type.
 */
public class TestConcurrentAlloc {

    static volatile int failures = 0;
    static final java.util.List<String> BAD = new java.util.ArrayList<String>();
    static final Object LOG_LOCK = new Object();

    // Cache the String.value reflection field once.
    static java.lang.reflect.Field STRING_VALUE_FIELD;
    static {
        try {
            STRING_VALUE_FIELD = String.class.getDeclaredField("value");
            STRING_VALUE_FIELD.setAccessible(true);
        } catch (Throwable t) {
            STRING_VALUE_FIELD = null;
        }
    }

    public static int testConcurrentStringBuild() {
        failures = 0;
        synchronized (LOG_LOCK) { BAD.clear(); }
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 500; i++) {
                    StringBuilder sb = new StringBuilder();
                    sb.append("thread");
                    sb.append(tid);
                    sb.append("_iter");
                    sb.append(i);
                    String result = sb.toString();
                    boolean isNull = (result == null);
                    boolean badPrefix = !isNull && !result.startsWith("thread");
                    if (isNull || badPrefix) {
                        failures++;
                        synchronized (LOG_LOCK) {
                            int strId = isNull ? 0 : System.identityHashCode(result);
                            int len = isNull ? -1 : result.length();
                            String byteIdStr = "?";
                            int byteLen = -1;
                            if (!isNull && STRING_VALUE_FIELD != null) {
                                try {
                                    Object v = STRING_VALUE_FIELD.get(result);
                                    if (v instanceof byte[]) {
                                        byte[] vb = (byte[]) v;
                                        byteIdStr = "0x" + Integer.toHexString(System.identityHashCode(vb));
                                        byteLen = vb.length;
                                    }
                                } catch (Throwable ignore) {}
                            }
                            String preview;
                            if (isNull) {
                                preview = "<null>";
                            } else {
                                StringBuilder hex = new StringBuilder();
                                int max = Math.min(len, 32);
                                for (int k = 0; k < max; k++) {
                                    char c = result.charAt(k);
                                    hex.append(String.format("%02x ", (int) c & 0xff));
                                }
                                preview = "len=" + len + " bytes=" + byteIdStr + " byteLen=" + byteLen
                                        + " strId=0x" + Integer.toHexString(strId)
                                        + " hex=[" + hex.toString().trim() + "] s=\"" + result + "\"";
                            }
                            BAD.add("tid=" + tid + " i=" + i + " " + preview);
                        }
                    }
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        synchronized (LOG_LOCK) {
            int n = Math.min(BAD.size(), 20);
            for (int i = 0; i < n; i++) {
                System.err.println("[BAD_STR] " + BAD.get(i));
            }
            if (BAD.size() > n) {
                System.err.println("[BAD_STR] ... and " + (BAD.size() - n) + " more");
            }
        }
        return failures;
    }

    public static int testConcurrentArrayAlloc() {
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 500; i++) {
                    byte[] arr = new byte[100];
                    arr[0] = 42;
                    arr[99] = 99;
                    if (arr[0] != 42 || arr[99] != 99) {
                        failures++;
                    }
                    String s = new String(arr, 0, 1);
                    if (s == null) failures++;
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        return failures;
    }

    public static int testConcurrentHashMap() {
        java.util.concurrent.ConcurrentHashMap<String, Integer> map =
            new java.util.concurrent.ConcurrentHashMap<>();
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 200; i++) {
                    map.put("key_" + tid + "_" + i, tid * 1000 + i);
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        // Verify all entries
        for (int t = 0; t < 4; t++) {
            for (int i = 0; i < 200; i++) {
                Integer val = map.get("key_" + t + "_" + i);
                if (val == null || val != t * 1000 + i) {
                    failures++;
                }
            }
        }
        return failures;
    }

    public static int testConcurrentLambda() {
        Thread[] threads = new Thread[4];
        for (int t = 0; t < threads.length; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 200; i++) {
                    // Each iteration creates a new lambda (invokedynamic)
                    java.util.function.IntUnaryOperator op = x -> x + tid;
                    int result = op.applyAsInt(i);
                    if (result != i + tid) {
                        failures++;
                    }
                }
            });
        }
        for (Thread t : threads) t.start();
        for (Thread t : threads) {
            try { t.join(); } catch (InterruptedException e) {}
        }
        return failures;
    }
}
