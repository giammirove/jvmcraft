public class SimpleReflect {
    public static void main(String[] args) {
        System.out.println("start");
        try {
            var ctors = SimpleReflect.class.getDeclaredConstructors();
            System.out.println("ctors=" + ctors.length);
        } catch (Exception e) {
            System.out.println("error");
        }
        System.out.println("DONE");
    }
}
