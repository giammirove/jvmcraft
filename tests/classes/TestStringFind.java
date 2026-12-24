import java.util.*;
public class TestStringFind {
    // Find which pairs collide on hashCode
    public static int testFindCollision() {
        for (int i = 0; i < 100; i++) {
            for (int j = i + 1; j < 100; j++) {
                String a = "k" + i;
                String b = "k" + j;
                if (a.hashCode() == b.hashCode()) {
                    // Return i*1000 + j to identify the pair
                    return -(i * 1000 + j);
                }
            }
        }
        return 1; // no collision
    }
    // Find which pairs have wrong equals
    public static int testFindWrongEquals() {
        for (int i = 0; i < 100; i++) {
            for (int j = i + 1; j < 100; j++) {
                String a = "k" + i;
                String b = "k" + j;
                if (a.equals(b)) {
                    // Return i*1000 + j to identify the pair
                    return -(i * 1000 + j);
                }
            }
        }
        return 1;
    }
}
