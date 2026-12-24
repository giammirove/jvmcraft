import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Random;
import java.util.zip.*;

/** Compression from and to arrays and buffers, with dictionaries, other levels and strategies, and broken data. */
public class ZipTest {
    static final byte[] TEXT = text();
    static final byte[] DICTIONARY = "minecraft:stone minecraft:dirt minecraft:oak_log".getBytes();

    static byte[] text() {
        Random random = new Random(7);
        String[] words = {"minecraft:", "stone ", "dirt ", "oak_log ", "x", "y=", "64 ", "\n"};
        StringBuilder s = new StringBuilder();
        while (s.length() < 40_000) s.append(random.nextInt(5) == 0 ? String.valueOf(random.nextInt()) : words[random.nextInt(words.length)]);
        return s.toString().getBytes();
    }

    static ByteBuffer buffer(boolean direct, int size) { return direct ? ByteBuffer.allocateDirect(size) : ByteBuffer.allocate(size); }

    static byte[] deflate(Deflater deflater, boolean directIn, boolean directOut, int step) {
        ByteBuffer in = buffer(directIn, TEXT.length).put(TEXT).flip(), out = buffer(directOut, 80_000);
        deflater.setInput(in);
        deflater.finish();
        while (!deflater.finished()) {
            out.limit(Math.min(out.capacity(), out.position() + step));
            deflater.deflate(out);
        }
        byte[] result = new byte[out.flip().remaining()];
        out.get(result);
        System.out.println(result.length + " " + Arrays.hashCode(result) + " adler " + deflater.getAdler() + " in " + deflater.getBytesRead() + " out " + deflater.getBytesWritten());
        return result;
    }

    static void inflate(Inflater inflater, byte[] data, boolean directIn, boolean directOut, int step) throws DataFormatException {
        ByteBuffer in = buffer(directIn, data.length).put(data).flip(), out = buffer(directOut, TEXT.length + 100);
        inflater.setInput(in);
        while (!inflater.finished()) {
            out.limit(Math.min(out.capacity(), out.position() + step));
            if (inflater.inflate(out) == 0 && inflater.needsDictionary()) {
                System.out.println("dictionary " + inflater.getAdler());
                inflater.setDictionary(directIn ? ByteBuffer.allocateDirect(DICTIONARY.length).put(DICTIONARY).flip() : ByteBuffer.wrap(DICTIONARY));
            }
        }
        byte[] result = new byte[out.flip().remaining()];
        out.get(result);
        System.out.println(Arrays.equals(result, TEXT) + " adler " + inflater.getAdler() + " left " + in.remaining() + " in " + inflater.getBytesRead());
    }

    static void fails(String what, byte[] data, boolean direct) {
        Inflater inflater = new Inflater();
        ByteBuffer in = buffer(direct, data.length).put(data).flip(), out = buffer(direct, 50_000);
        inflater.setInput(in);
        try {
            int n = inflater.inflate(out);
            System.out.println(what + ": " + n + " finished " + inflater.finished() + " needs input " + inflater.needsInput());
        } catch (DataFormatException e) {
            System.out.println(what + ": " + e + " at " + in.position() + ", " + out.position() + ", " + inflater.getTotalIn() + ", " + inflater.getTotalOut());
        }
        inflater.end();
    }

    public static void main(String[] args) throws Exception {
        boolean[] both = {false, true};
        for (boolean in : both) for (boolean out : both) for (boolean nowrap : both) {
            Deflater deflater = new Deflater(Deflater.DEFAULT_COMPRESSION, nowrap);
            Inflater inflater = new Inflater(nowrap);
            for (int step : new int[] {80_000, 100}) {
                inflate(inflater, deflate(deflater, in, out, step), in, out, step);
                deflater.reset();
                inflater.reset();
            }
            deflater.end();
            inflater.end();
        }

        for (int level = 0; level <= 9; level++) for (int strategy = 0; strategy <= 2; strategy++) {
            Deflater deflater = new Deflater(level);
            deflater.setStrategy(strategy);
            inflate(new Inflater(), deflate(deflater, true, true, 80_000), true, true, 80_000);
        }

        // Another level in the middle, and flushes.
        Deflater changing = new Deflater(1);
        byte[] out = new byte[80_000];
        changing.setInput(TEXT, 0, 20_000);
        int n = changing.deflate(out, 0, out.length, Deflater.SYNC_FLUSH);
        changing.setLevel(9);
        changing.setInput(TEXT, 20_000, 10_000);
        n += changing.deflate(out, n, out.length - n, Deflater.FULL_FLUSH);
        changing.setStrategy(Deflater.HUFFMAN_ONLY);
        changing.setInput(TEXT, 30_000, TEXT.length - 30_000);
        changing.finish();
        while (!changing.finished()) n += changing.deflate(out, n, out.length - n);
        System.out.println(n + " " + Arrays.hashCode(Arrays.copyOf(out, n)));
        inflate(new Inflater(), Arrays.copyOf(out, n), false, true, 1_000);

        for (boolean direct : both) {
            Deflater deflater = new Deflater();
            if (direct) deflater.setDictionary(ByteBuffer.allocateDirect(DICTIONARY.length).put(DICTIONARY).flip()); else deflater.setDictionary(DICTIONARY);
            inflate(new Inflater(), deflate(deflater, direct, direct, 80_000), direct, direct, 80_000);
        }
        for (boolean nowrap : both) {
            try {
                new Inflater(nowrap).setDictionary(DICTIONARY);
                System.out.println("dictionary taken");
            } catch (IllegalArgumentException e) {
                System.out.println(e);
            }
        }

        byte[] good = deflate(new Deflater(), false, false, 80_000);
        for (boolean direct : both) {
            fails("empty", new byte[0], direct);
            fails("header", new byte[] {1, 2, 3, 4}, direct);
            fails("cut", Arrays.copyOf(good, good.length / 2), direct);
            byte[] broken = good.clone();
            for (int i = 3_000; i < 3_100; i++) broken[i] = (byte) 0xff;
            fails("broken", broken, direct);
            broken = good.clone();
            broken[good.length - 1]++;
            fails("checksum", broken, direct);
        }

        for (Checksum sum : new Checksum[] {new CRC32(), new Adler32(), new CRC32C()}) {
            sum.update(200);
            sum.update(TEXT, 5, 30_000);
            sum.update(ByteBuffer.allocateDirect(TEXT.length).put(TEXT).position(3).limit(20_000));
            sum.update(ByteBuffer.wrap(TEXT, 10, 0));
            System.out.println(sum.getValue());
        }
    }
}
