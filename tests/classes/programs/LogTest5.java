import java.lang.reflect.Constructor;

public class LogTest5 {
    public static void main(String[] args) {
        try {
            Constructor<?> c = Class.forName("java.util.logging.LogManager")
                .getDeclaredConstructor();
            c.setAccessible(true);
            Object lm = c.newInstance();
            System.out.println("created: " + lm.getClass().getName());
            // Check if configurationLock is set
            java.lang.reflect.Field f = lm.getClass().getDeclaredField("configurationLock");
            f.setAccessible(true);
            System.out.println("configurationLock: " + f.get(lm));
        } catch (Throwable t) {
            System.out.println("ERR: " + t.getClass().getName() + ": " + t.getMessage());
            if (t.getCause() != null)
                System.out.println("CAUSE: " + t.getCause().getClass().getName() + ": " + t.getCause().getMessage());
        }
    }
}
