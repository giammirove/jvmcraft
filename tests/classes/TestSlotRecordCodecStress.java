import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;
import java.util.function.*;
import java.util.stream.*;

/**
 * Stress test for RecordCodecBuilder-like patterns.
 * Exercises the exact MH dispatch paths that Minecraft's codec uses:
 * - Lambda capturing record component accessors
 * - Function composition via andThen/compose
 * - Passing long/int offsets through MH chains
 * - VarHandle + Unsafe array access patterns
 * - Nested record creation through factory MH
 */
public class TestSlotRecordCodecStress {

    // === Records mimicking Minecraft's codec types ===

    record Ingredient(String name, int amount) {}
    record Recipe(String title, List<Ingredient> ingredients, boolean vegetarian) {}
    record Position(int x, int y, int z) {}
    record Entity(String type, Position pos, long uuid, double health) {}
    record Inventory(List<String> slots, int selectedSlot, long lastModified) {}
    record GameState(Entity player, Inventory inventory, List<Entity> mobs, int tick) {}

    // === Test 1: Build codec-like accessor chain with Function composition ===
    public static int testFunctionComposition() {
        // Simulate RecordCodecBuilder: create accessor functions for each field
        Function<Recipe, String> getTitle = Recipe::title;
        Function<Recipe, List<Ingredient>> getIngredients = Recipe::ingredients;
        Function<Recipe, Boolean> getVegetarian = Recipe::vegetarian;

        Recipe r = new Recipe("Pasta", List.of(new Ingredient("flour", 200), new Ingredient("egg", 2)), true);

        if (!"Pasta".equals(getTitle.apply(r))) return -1;
        if (getIngredients.apply(r).size() != 2) return -2;
        if (!getVegetarian.apply(r)) return -3;

        // Compose: Recipe -> Ingredients -> size
        Function<Recipe, Integer> ingredientCount = getIngredients.andThen(List::size);
        if (ingredientCount.apply(r) != 2) return -4;

        return 1;
    }

    // === Test 2: MethodHandle-based accessor dispatch (like codec field readers) ===
    public static int testMHAccessorDispatch() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();

            // Create MH for each Entity field
            MethodHandle getType = lookup.findVirtual(Entity.class, "type", MethodType.methodType(String.class));
            MethodHandle getPos = lookup.findVirtual(Entity.class, "pos", MethodType.methodType(Position.class));
            MethodHandle getUuid = lookup.findVirtual(Entity.class, "uuid", MethodType.methodType(long.class));
            MethodHandle getHealth = lookup.findVirtual(Entity.class, "health", MethodType.methodType(double.class));

            Entity e = new Entity("zombie", new Position(10, 64, -5), 123456789L, 20.0);

            // Invoke each accessor MH
            String type = (String) getType.invoke(e);
            if (!"zombie".equals(type)) return -1;

            Position pos = (Position) getPos.invoke(e);
            if (pos.x() != 10 || pos.y() != 64 || pos.z() != -5) return -2;

            long uuid = (long) getUuid.invoke(e);
            if (uuid != 123456789L) return -3;

            double health = (double) getHealth.invoke(e);
            if (Math.abs(health - 20.0) > 0.001) return -4;

            return 1;
        } catch (Throwable t) {
            return -100;
        }
    }

    // === Test 3: Factory MH with mixed arg types (like codec deserialize) ===
    public static int testFactoryMH() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();

            // Create a factory MH for Entity (simulates codec deserialization)
            MethodHandle factory = lookup.findConstructor(Entity.class,
                MethodType.methodType(void.class, String.class, Position.class, long.class, double.class));

            Position pos = new Position(1, 2, 3);
            Entity e = (Entity) factory.invoke("creeper", pos, 999L, 15.5);

            if (!"creeper".equals(e.type())) return -1;
            if (e.pos().x() != 1) return -2;
            if (e.uuid() != 999L) return -3;
            if (Math.abs(e.health() - 15.5) > 0.001) return -4;

            return 1;
        } catch (Throwable t) {
            return -100;
        }
    }

    // === Test 4: MH insertArguments + invokeWithArguments (codec builder pattern) ===
    public static int testInsertArguments() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();

            // Simulate codec that pre-binds some arguments
            MethodHandle factory = lookup.findConstructor(Ingredient.class,
                MethodType.methodType(void.class, String.class, int.class));

            // Bind the name, leaving amount free
            MethodHandle boundFactory = MethodHandles.insertArguments(factory, 0, "sugar");

            Ingredient i = (Ingredient) boundFactory.invoke(500);
            if (!"sugar".equals(i.name())) return -1;
            if (i.amount() != 500) return -2;

            // invokeWithArguments (varargs path)
            Ingredient i2 = (Ingredient) factory.invokeWithArguments("salt", 10);
            if (!"salt".equals(i2.name())) return -3;
            if (i2.amount() != 10) return -4;

            return 1;
        } catch (Throwable t) {
            return -100;
        }
    }

    // === Test 5: Record with nested record field — equals via ObjectMethods.bootstrap ===
    public static int testDeepConstruction() {
        try {
            // Entity has: String, Position(record), long, double
            Entity e1 = new Entity("test", new Position(1, 2, 3), 42L, 1.0);
            Entity e2 = new Entity("test", new Position(1, 2, 3), 42L, 1.0);
            if (!e1.equals(e2)) return -1;
            return 1;
        } catch (Throwable t) {
            return -100;
        }
    }

    // === Test 6: UnaryOperator chain (exactly what kv.a does) ===
    public static int testUnaryOperatorChain() {
        try {
            // This mimics: kv.a(String, UnaryOperator<ku$a>) which is the failing method
            record Builder(String name, int flags, List<String> tags) {}

            // Create builder via UnaryOperator chain (like Minecraft's component registration)
            UnaryOperator<List<String>> addTag = tags -> {
                List<String> newTags = new ArrayList<>(tags);
                newTags.add("new_tag");
                return newTags;
            };

            List<String> initial = List.of("tag1", "tag2");
            List<String> result = addTag.apply(new ArrayList<>(initial));
            if (result.size() != 3) return -1;
            if (!"new_tag".equals(result.get(2))) return -2;

            // Chain multiple operators
            UnaryOperator<Builder> setName = b -> new Builder("modified", b.flags(), b.tags());
            UnaryOperator<Builder> setFlags = b -> new Builder(b.name(), b.flags() | 0x10, b.tags());
            UnaryOperator<Builder> combined = setName.andThen(setFlags)::apply;

            Builder b = new Builder("original", 0x01, List.of("a"));
            Builder modified = combined.apply(b);
            if (!"modified".equals(modified.name())) return -3;
            if (modified.flags() != 0x11) return -4;

            return 1;
        } catch (Throwable t) {
            return -100;
        }
    }

    // === Test 7: Stream + Record + lambda (codec-like map/flatMap) ===
    public static int testStreamRecordLambda() {
        List<Ingredient> ingredients = List.of(
            new Ingredient("flour", 200),
            new Ingredient("sugar", 100),
            new Ingredient("butter", 150),
            new Ingredient("egg", 2),
            new Ingredient("milk", 250)
        );

        // Map operation (like codec field transformation)
        List<String> names = ingredients.stream()
            .map(Ingredient::name)
            .collect(Collectors.toList());
        if (names.size() != 5) return -1;
        if (!"flour".equals(names.get(0))) return -2;

        // Filter + map (like codec validation)
        int totalLargeAmounts = ingredients.stream()
            .filter(i -> i.amount() > 100)
            .mapToInt(Ingredient::amount)
            .sum();
        if (totalLargeAmounts != 600) return -3; // 200 + 150 + 250

        // Reduce (like codec accumulator)
        Optional<Ingredient> largest = ingredients.stream()
            .max(Comparator.comparingInt(Ingredient::amount));
        if (!largest.isPresent()) return -4;
        if (!"milk".equals(largest.get().name())) return -5;

        return 1;
    }

    // === Test 8: Long/Double args through MH chain (the expand_slots bug pattern) ===
    public static int testLongDoubleArgsInMH() {
        try {
            MethodHandles.Lookup lookup = MethodHandles.lookup();

            // Method with long and double params
            MethodHandle target = lookup.findStatic(TestSlotRecordCodecStress.class,
                "helperLongDouble",
                MethodType.methodType(long.class, long.class, double.class, int.class));

            // Direct call
            long r1 = (long) target.invoke(100L, 3.14, 7);
            if (r1 != 107L) return -1; // 100 + 7

            // Through insertArguments (bind long)
            MethodHandle bound = MethodHandles.insertArguments(target, 0, 200L);
            long r2 = (long) bound.invoke(2.71, 13);
            if (r2 != 213L) return -2; // 200 + 13

            // Through insertArguments (bind double)
            MethodHandle bound2 = MethodHandles.insertArguments(target, 1, 9.99);
            long r3 = (long) bound2.invoke(300L, 17);
            if (r3 != 317L) return -3; // 300 + 17

            // foldArguments with valid types:
            // target = (long, double, int) -> long
            // combiner = (double, int) -> long  (matches target[1..] suffix)
            MethodHandle folder = lookup.findStatic(TestSlotRecordCodecStress.class,
                "helperFoldLong2",
                MethodType.methodType(long.class, double.class, int.class));
            MethodHandle folded = MethodHandles.foldArguments(target, folder);
            // folded type = (double, int) -> long
            // Calls: combiner(double, int) -> long V, then target(V, double, int) -> long
            long r4 = (long) folded.invoke(2.0, 50);
            if (r4 != 100L) return -4; // fold(2.0, 50)=50L, then target(50L, 2.0, 50)=50+50=100

            // Permute with long/double
            MethodHandle permuted = MethodHandles.permuteArguments(target,
                MethodType.methodType(long.class, int.class, double.class, long.class),
                2, 1, 0);
            long r5 = (long) permuted.invoke(7, 3.14, 100L);
            if (r5 != 107L) return -5; // permuted to target(100L, 3.14, 7)

            return 1;
        } catch (Throwable t) {
            t.printStackTrace();
            return -100;
        }
    }

    public static long helperLongDouble(long base, double unused, int add) {
        return base + add;
    }

    public static long helperFoldLong2(double d, int x) {
        return (long) x;
    }
}
