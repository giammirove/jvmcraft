public class LambdaTest {
    interface MyFunc { String call(); }
    public static void main(String[] args) {
        MyFunc f = () -> "hello lambda";
        System.out.println(f.call());
    }
}
