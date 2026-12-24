public class TestConcatArray {
    public static int testStoreInArray() {
        String[] arr = new String[55];
        for (int i = 0; i < 55; i++) {
            arr[i] = "k" + i;
        }
        return arr[54].length() == 3 ? 1 : -arr[54].length();
    }
    public static int testStoreInLocal() {
        String last = null;
        for (int i = 0; i < 55; i++) {
            last = "k" + i;
        }
        return last.length() == 3 ? 1 : -last.length();
    }
}
