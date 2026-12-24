import java.util.zip.*;
import java.util.Arrays;

public class TestZip {
    // Deflate then inflate a payload; verify round-trip identity.
    public static int testRoundtrip() {
        try {
            byte[] data = new byte[2000];
            for (int i = 0; i < data.length; i++) data[i] = (byte) ((i * 31 + 7) % 100);

            Deflater def = new Deflater();
            def.setInput(data);
            def.finish();
            byte[] comp = new byte[4096];
            int clen = def.deflate(comp);
            def.end();
            if (clen <= 0) return -1;

            Inflater inf = new Inflater();
            inf.setInput(comp, 0, clen);
            byte[] out = new byte[4096];
            int olen = inf.inflate(out);
            inf.end();
            if (olen != data.length) return -(1000 + olen);

            for (int i = 0; i < data.length; i++) {
                if (out[i] != data[i]) return -(2000 + i);
            }
            return 1;
        } catch (Throwable t) { System.out.println("testRoundtrip: " + t); return -99; }
    }

    // nowrap (raw deflate) round-trip — exercises the no-zlib-header path.
    public static int testRawRoundtrip() {
        try {
            byte[] data = "hello deflate world, hello deflate world".getBytes();
            Deflater def = new Deflater(Deflater.DEFAULT_COMPRESSION, true);
            def.setInput(data);
            def.finish();
            byte[] comp = new byte[256];
            int clen = def.deflate(comp);
            def.end();

            Inflater inf = new Inflater(true);
            inf.setInput(comp, 0, clen);
            byte[] out = new byte[256];
            int olen = inf.inflate(out);
            inf.end();
            if (olen != data.length) return -(1000 + olen);
            for (int i = 0; i < data.length; i++) if (out[i] != data[i]) return -(2000 + i);
            return 1;
        } catch (Throwable t) { System.out.println("testRawRoundtrip: " + t); return -99; }
    }

    public static void main(String[] args) {
        System.out.println("roundtrip=" + testRoundtrip());
        System.out.println("raw=" + testRawRoundtrip());
    }
}
