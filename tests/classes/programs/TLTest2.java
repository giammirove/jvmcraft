public class TLTest2 {
    static ThreadLocal<StringBuilder> tl = ThreadLocal.withInitial(StringBuilder::new);
    public static void main(String[] args) {
        StringBuilder sb = tl.get();
        sb.append("works!");
        System.out.println(sb.toString());
    }
}
