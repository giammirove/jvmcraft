package gnu.testlet;

import java.io.*;
import java.lang.reflect.InvocationTargetException;
import java.nio.file.*;
import java.util.List;

/**
 * Runs tests of Mauve, and counts their checks.
 *   runCurated()     those of java.lang that `make test` has: how many checks fail
 *   main(FILE FROM)  those that FILE names, from that line on, for mauve.py
 */
public class MauveRunner extends TestHarness {
    private static final String CURATED = """
        Boolean.BooleanTest Boolean.compareToBoolean Boolean.constructor Boolean.equals_Boolean Boolean.get
        Boolean.hashcode_Boolean Boolean.new_Boolean Boolean.parseBoolean Boolean.toString Boolean.value
        Boolean.valueOfBoolean Boolean.valueOfString Byte.ByteTest Byte.byteDivide Byte.constructor Byte.new_Byte
        Byte.parseByte Byte.parseByteRadix Byte.toString Byte.valueOfByte Byte.valueOfString Byte.valueOfStringRadix
        Character.Blocks Character.Blocks15 Character.CharacterTest Character.classify Character.classify12
        Character.constructor Character.consts Character.digit Character.equals_Character Character.forDigit
        Character.getNumericValue Character.getType Character.getType12 Character.hash Character.to
        Double.DoubleSetterTest Double.DoubleTest Double.compare Double.compareTo Double.constructor
        Double.doubleToInt Double.doubleToLong Double.doubleToLongBits Double.doubleToRawLongBits Double.new_Double
        Double.parseDouble Double.toHexString Double.valueOf Double.valueOfDouble Float.FloatTest Float.compare
        Float.compareTo Float.floatToInt Float.floatToIntBits Float.floatToLong Float.floatToRawIntBits
        Float.new_Float Float.parseFloat Float.toHexString Float.valueOf Float.valueOfFloat Integer.IntegerTest
        Integer.Tests15 Integer.compareTo Integer.constructor Integer.decode Integer.integerDivide
        Integer.integerModulo Integer.new_Integer Integer.parseInt Integer.parseIntRadix Integer.toString
        Long.LongTest Long.Tests15 Long.compareTo Long.constructor Long.decode Long.getLong Long.longDivide
        Long.longModulo Long.new_Long Long.parseLongRadix Long.toString Object.ObjectTest Object.clone
        Object.constructor Short.ShortTest Short.constructor Short.hash Short.toString String.CASE_INSENSITIVE_ORDER
        String.ConsCharset String.StringTest String.charAt String.compareTo String.constructor String.equals
        String.getBytes String.getBytes13 String.getBytes14 String.hash String.indexOf String.new_String
        String.replaceAll String.split String.startsWith String.substring String.surrogate String.to
        """;
    private static final int SECONDS = 20;

    private int passed, failed;
    private String point = "";
    private final StringBuilder failures = new StringBuilder();

    private void fail1(String what) {
        failed++;
        if (failed <= 12) failures.append(' ').append(what.replaceAll("\\s+", "_"));
    }

    public void check(boolean result) {
        if (result) passed++;
        else fail1(point + "#" + (passed + failed + 1));
    }
    public void checkPoint(String name) { point = name == null ? "" : name; }
    public void verbose(String message) {}
    public void debug(String message) {}
    public void debug(String message, boolean newline) {}
    public void debug(Throwable t) {}
    public void debug(Object[] o, String desc) {}

    public File getResourceFile(String name) throws ResourceNotFoundException {
        File file = new File(getSourceDirectory(), name.replace('#', '/'));
        if (!file.exists()) throw new ResourceNotFoundException(name);
        return file;
    }
    public InputStream getResourceStream(String name) throws ResourceNotFoundException {
        try {
            return new FileInputStream(getResourceFile(name));
        } catch (FileNotFoundException e) {
            throw new ResourceNotFoundException(name);
        }
    }
    public Reader getResourceReader(String name) throws ResourceNotFoundException {
        return new BufferedReader(new InputStreamReader(getResourceStream(name)));
    }

    private void run(String name) {
        try {
            ((Testlet) Class.forName(name).getDeclaredConstructor().newInstance()).test(this);
        } catch (Throwable e) {
            fail1("THROWN:" + (e instanceof InvocationTargetException && e.getCause() != null ? e.getCause() : e).getClass().getName());
        }
    }

    public static int runCurated() {
        int failed = 0;
        for (String name : CURATED.trim().split("\\s+")) {
            MauveRunner harness = new MauveRunner();
            harness.run("gnu.testlet.java.lang." + name);
            System.out.println(name + " " + harness.passed + " " + harness.failed + harness.failures);
            failed += harness.failed;
        }
        return failed;
    }

    public static void main(String[] args) throws Exception {
        List<String> names = Files.readAllLines(Path.of(args[0]));
        PrintStream out = System.out;
        for (int i = Integer.parseInt(args[1]); i < names.size(); i++) {
            String name = names.get(i);
            MauveRunner harness = new MauveRunner();
            out.println("START " + i);
            Thread thread = new Thread(() -> harness.run(name), "testlet");
            thread.setDaemon(true);
            thread.start();
            thread.join(SECONDS * 1000);
            // A test may have changed it.
            System.setOut(out);
            if (thread.isAlive()) {
                out.println("RESULT " + name + " TIMEOUT");
                Runtime.getRuntime().halt(3);
            }
            out.println("RESULT " + name + " " + harness.passed + " " + harness.failed + harness.failures);
        }
        Runtime.getRuntime().halt(0);
    }
}
