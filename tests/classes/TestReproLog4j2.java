import java.lang.reflect.*;
import java.util.*;

/**
 * Reproduce with deep hierarchy and many fields (like PatternLayout$Builder extends AbstractLayout$Builder).
 */
public class TestReproLog4j2 {
    // Simulate AbstractLayout$Builder (grandparent)
    static class AbstractBuilder {
        Object configuration;
        byte[] header;
        byte[] footer;
    }
    // Simulate PatternLayout$Builder (parent)
    static class PatternBuilder extends AbstractBuilder {
        String pattern;
        Object patternSelector;
        Object regexReplacement;
        Object charset;
        boolean alwaysWriteExceptions;
        boolean disableAnsi;
        boolean noConsoleNoAnsi;
        String headerStr;
        String footerStr;
    }
    // Simulate RollingRandomAccessFileAppender$Builder
    static class FileBuilder extends AbstractBuilder {
        String fileName;
        String filePattern;
        Object policy;
        Object strategy;
        boolean append;
        boolean immediateFlush;
        int bufferSize;
        String advertiseUri;
    }

    // Factory method (like QueueLogAppender.createAppender)
    public static Object createQueue(String name, String filter, Object layout, Object filter2, String factory) {
        return "queue:" + name;
    }

    // Walk all fields (like TypeUtil.getAllDeclaredFields)
    static List<Field> getAllFields(Class<?> clazz) {
        List<Field> result = new ArrayList<>();
        while (clazz != Object.class) {
            Collections.addAll(result, clazz.getDeclaredFields());
            clazz = clazz.getSuperclass();
        }
        return result;
    }

    public static int test() {
        try {
            // Step 1: Method.invoke with multiple params (like QueueLogAppender.createAppender)
            Method factory = TestReproLog4j2.class.getDeclaredMethod(
                "createQueue", String.class, String.class, Object.class, Object.class, String.class);
            factory.setAccessible(true);
            Object q = factory.invoke(null, "Q", null, "layout", null, null);
            if (q == null) return -10;

            // Step 2: injectFields on PatternBuilder (like PluginBuilder does for PatternLayout)
            PatternBuilder pb = new PatternBuilder();
            List<Field> patternFields = getAllFields(PatternBuilder.class);
            AccessibleObject.setAccessible(patternFields.toArray(new AccessibleObject[0]), true);
            for (Field f : patternFields) {
                if (f.getType() == String.class) f.set(pb, "val_" + f.getName());
                else if (f.getType() == boolean.class) f.set(pb, Boolean.TRUE);
                else if (f.getType() == int.class) f.set(pb, Integer.valueOf(42));
            }
            if (!"val_pattern".equals(pb.pattern)) return -1;
            if (!pb.alwaysWriteExceptions) return -2;

            // Step 3: injectFields on FileBuilder (different class, like PluginBuilder for RollingFile)
            FileBuilder fb = new FileBuilder();
            List<Field> fileFields = getAllFields(FileBuilder.class);
            AccessibleObject.setAccessible(fileFields.toArray(new AccessibleObject[0]), true);
            for (Field f : fileFields) {
                if (f.getType() == String.class) f.set(fb, "file_" + f.getName());
                else if (f.getType() == boolean.class) f.set(fb, Boolean.FALSE);
                else if (f.getType() == int.class) f.set(fb, Integer.valueOf(8192));
            }
            if (!"file_fileName".equals(fb.fileName)) return -3;
            if (fb.bufferSize != 8192) return -4;
            if (fb.append) return -5;

            // Step 4: injectFields AGAIN on a second PatternBuilder (reuses accessors from step 2)
            PatternBuilder pb2 = new PatternBuilder();
            for (Field f : patternFields) {
                if (f.getType() == String.class) f.set(pb2, "second_" + f.getName());
                else if (f.getType() == boolean.class) f.set(pb2, Boolean.FALSE);
                else if (f.getType() == int.class) f.set(pb2, Integer.valueOf(99));
            }
            if (!"second_pattern".equals(pb2.pattern)) return -6;
            if (pb2.disableAnsi) return -7;

            return 1;
        } catch (Exception e) {
            System.out.println("test: " + e.getClass().getSimpleName() + ": " + e.getMessage());
            e.printStackTrace(System.out);
            return -99;
        }
    }

    public static void main(String[] args) {
        System.out.println("result: " + test());
    }
}
