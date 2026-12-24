public class LineSepTest {
    public static void main(String[] args) {
        String ls = System.lineSeparator();
        System.out.println("ls=" + (ls == null ? "null" : "'" + ls.replace("\n", "\\n") + "'"));
    }
}
