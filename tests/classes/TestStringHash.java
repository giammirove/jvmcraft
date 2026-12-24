import java.util.*;
public class TestStringHash {
    public static int testHashCodes() {
        Set<Integer> hashes = new HashSet<>();
        int collisions = 0;
        for (int i = 0; i < 100; i++) {
            String s = "k" + i;
            int h = s.hashCode();
            if (!hashes.add(h)) collisions++;
        }
        // Should be 0 collisions for "k0".."k99"
        return collisions == 0 ? 1 : -collisions;
    }
    public static int testEquals() {
        // Check that different strings are not equal
        int wrongEquals = 0;
        for (int i = 0; i < 100; i++) {
            for (int j = i + 1; j < 100; j++) {
                if (("k" + i).equals("k" + j)) wrongEquals++;
            }
        }
        return wrongEquals == 0 ? 1 : -wrongEquals;
    }
}
