import java.util.*;

/**
 * Real-world benchmark patterns from Minecraft server + general Java server workloads.
 * No lambdas, no streams — just loops, collections, strings, objects.
 */
public class BenchReal {

    // =========================================================================
    // 1. HASHMAP — The #1 hot data structure in Minecraft (block states, registries)
    // =========================================================================

    static int benchHashMapPutGet() {
        HashMap<String, Integer> map = new HashMap<>();
        for (int i = 0; i < 50000; i++) {
            map.put("key" + i, i);
        }
        int sum = 0;
        for (int i = 0; i < 50000; i++) {
            Integer v = map.get("key" + i);
            if (v != null) sum += v;
        }
        return sum;
    }

    // =========================================================================
    // 2. ARRAYLIST iteration — entity lists, chunk sections, tick lists
    // =========================================================================

    static int benchArrayListIterate() {
        ArrayList<Integer> list = new ArrayList<>();
        for (int i = 0; i < 100000; i++) {
            list.add(i);
        }
        int sum = 0;
        for (int iter = 0; iter < 10; iter++) {
            for (int i = 0; i < list.size(); i++) {
                sum += list.get(i);
            }
        }
        return sum;
    }

    // =========================================================================
    // 3. STRING OPERATIONS — NBT parsing, command parsing, chat formatting
    // =========================================================================

    static int benchStringBuild() {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 50000; i++) {
            sb.append("chunk_");
            sb.append(i);
            sb.append(',');
        }
        return sb.length();
    }

    static int benchStringSplit() {
        String data = "minecraft:stone,minecraft:dirt,minecraft:grass_block,minecraft:cobblestone,minecraft:oak_planks";
        int count = 0;
        for (int iter = 0; iter < 50000; iter++) {
            int start = 0;
            for (int i = 0; i <= data.length(); i++) {
                if (i == data.length() || data.charAt(i) == ',') {
                    count++;
                    start = i + 1;
                }
            }
        }
        return count;
    }

    // =========================================================================
    // 4. OBJECT GRAPH traversal — entity component systems, chunk neighbors
    // =========================================================================

    static class Entity {
        int x, y, z;
        int health;
        String type;
        Entity next;
        Entity(int x, int y, int z, int hp, String type, Entity next) {
            this.x = x; this.y = y; this.z = z;
            this.health = hp; this.type = type; this.next = next;
        }
    }

    static int benchEntityTraversal() {
        // Build a chain of 5000 entities
        Entity head = null;
        for (int i = 0; i < 5000; i++) {
            head = new Entity(i * 3, i * 2, i, 20, "zombie", head);
        }
        // Simulate 500 ticks: traverse all entities, compute bounding box
        int totalHealth = 0;
        for (int tick = 0; tick < 500; tick++) {
            Entity e = head;
            while (e != null) {
                totalHealth += e.health;
                e.x += 1;
                e = e.next;
            }
        }
        return totalHealth;
    }

    // =========================================================================
    // 5. ARRAY-HEAVY — chunk data (16x16x16 sections), light levels, block IDs
    // =========================================================================

    static int benchChunkFill() {
        // Simulate filling a 16x16x16 chunk section with block IDs
        int[] blocks = new int[4096]; // 16*16*16
        for (int iter = 0; iter < 500; iter++) {
            for (int y = 0; y < 16; y++) {
                for (int x = 0; x < 16; x++) {
                    for (int z = 0; z < 16; z++) {
                        int idx = y * 256 + x * 16 + z;
                        blocks[idx] = (y < 4) ? 1 : (y < 8) ? 3 : 0; // stone/dirt/air
                    }
                }
            }
        }
        int sum = 0;
        for (int i = 0; i < blocks.length; i++) sum += blocks[i];
        return sum;
    }

    static long benchBlockLightPropagation() {
        // Simulate light level propagation in a flat array (simplified)
        byte[] light = new byte[4096];
        light[2048] = 15; // light source in the middle
        long changes = 0;
        for (int pass = 0; pass < 200; pass++) {
            for (int i = 1; i < 4095; i++) {
                int maxNeighbor = Math.max(light[i - 1] & 0xFF, light[i + 1] & 0xFF);
                if (maxNeighbor - 1 > (light[i] & 0xFF)) {
                    light[i] = (byte)(maxNeighbor - 1);
                    changes++;
                }
            }
        }
        return changes;
    }

    // =========================================================================
    // 6. NESTED LOOPS with object access — collision detection, pathfinding
    // =========================================================================

    static int benchCollisionCheck() {
        // N^2 collision check between entities (simplified)
        int[] xs = new int[2000];
        int[] ys = new int[2000];
        int seed = 42;
        for (int i = 0; i < 2000; i++) {
            seed = seed * 1103515245 + 12345;
            xs[i] = (seed >> 16) & 0xFF;
            seed = seed * 1103515245 + 12345;
            ys[i] = (seed >> 16) & 0xFF;
        }
        int collisions = 0;
        for (int i = 0; i < 2000; i++) {
            for (int j = i + 1; j < 2000; j++) {
                int dx = xs[i] - xs[j];
                int dy = ys[i] - ys[j];
                if (dx * dx + dy * dy < 100) {
                    collisions++;
                }
            }
        }
        return collisions;
    }

    // =========================================================================
    // 7. MIXED — registry lookup pattern (HashMap + string + array)
    // =========================================================================

    static int benchRegistryLookup() {
        // Simulate block registry: name -> id mapping + id -> properties array
        HashMap<String, Integer> registry = new HashMap<>();
        String[] names = {"stone", "dirt", "grass", "cobble", "planks", "sand",
                         "gravel", "iron_ore", "gold_ore", "diamond_ore",
                         "coal_ore", "log", "leaves", "glass", "wool", "brick"};
        for (int i = 0; i < names.length; i++) {
            registry.put(names[i], i);
        }
        int[] hardness = {15, 5, 6, 20, 10, 5, 6, 30, 30, 30, 30, 10, 2, 3, 4, 20};

        int totalHardness = 0;
        for (int iter = 0; iter < 100000; iter++) {
            String name = names[iter % names.length];
            Integer id = registry.get(name);
            if (id != null) {
                totalHardness += hardness[id];
            }
        }
        return totalHardness;
    }

    // =========================================================================
    // 8. BYTE ARRAY processing — packet parsing, NBT deserialization
    // =========================================================================

    static int benchPacketParse() {
        // Simulate reading VarInts from a byte buffer (Minecraft protocol)
        byte[] packet = new byte[1024];
        for (int i = 0; i < packet.length; i++) {
            packet[i] = (byte)((i % 5 == 4) ? (i & 0x7F) : (i | 0x80));
        }
        int result = 0;
        for (int iter = 0; iter < 10000; iter++) {
            int pos = 0;
            while (pos < packet.length - 5) {
                // Read VarInt
                int value = 0;
                int shift = 0;
                byte b;
                do {
                    b = packet[pos++];
                    value |= (b & 0x7F) << shift;
                    shift += 7;
                } while ((b & 0x80) != 0 && shift < 35 && pos < packet.length);
                result += value;
            }
        }
        return result;
    }

    // =========================================================================
    // RUNNER
    // =========================================================================

    public static void main(String[] args) {
        System.out.println("=== Real-World Benchmark ===");

        Timing.time("hashmap_50K", () -> benchHashMapPutGet());
        Timing.time("arraylist_1M", () -> benchArrayListIterate());
        Timing.time("string_build_50K", () -> benchStringBuild());
        Timing.time("string_split_50K", () -> benchStringSplit());
        Timing.time("entity_traverse", () -> benchEntityTraversal());
        Timing.time("chunk_fill_500", () -> benchChunkFill());
        Timing.time("light_propagate", () -> benchBlockLightPropagation());
        Timing.time("collision_500", () -> benchCollisionCheck());
        Timing.time("registry_100K", () -> benchRegistryLookup());
        Timing.time("packet_parse_10K", () -> benchPacketParse());

        System.out.println("DONE");
    }
}
