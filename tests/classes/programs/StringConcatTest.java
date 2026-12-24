public class StringConcatTest {
    public static void main(String[] args) {
        // Test 1: String + String (constant fold)
        String s1 = "hello" + " world";
        System.out.println(s1);
        
        // Test 2: String + int (Species_LJ)
        int x = 42;
        String s2 = "x=" + x;
        System.out.println(s2);
        
        // Test 3: Multiple concats
        String s3 = "a=" + 1 + " b=" + 2;
        System.out.println(s3);
        
        System.out.println("DONE");
    }
}
