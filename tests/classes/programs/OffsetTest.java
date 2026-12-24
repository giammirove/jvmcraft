public class OffsetTest {
    static int parentField = 42;
    int childField = 99;
    
    public static void main(String[] args) {
        // Simple test: just print to verify basic execution works
        System.out.println("OffsetTest running");
        System.out.println("parentField=" + parentField);
        OffsetTest obj = new OffsetTest();
        System.out.println("childField=" + obj.childField);
        System.out.println("DONE");
    }
}
