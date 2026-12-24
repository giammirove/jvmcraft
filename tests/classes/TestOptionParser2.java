import joptsimple.OptionParser;
import joptsimple.OptionSet;
import joptsimple.OptionSpec;

/** The options of net.minecraft.server.Main, parsed from an empty command line. 0 = passed. */
public class TestOptionParser2 {
    public static int testParseEmpty() {
        OptionParser parser = new OptionParser();
        OptionSpec<Void> nogui = parser.accepts("nogui");
        OptionSpec<Void> demo = parser.accepts("demo");
        parser.accepts("help").forHelp();
        OptionSpec<String> universe = parser.accepts("universe").withRequiredArg().defaultsTo(".");
        OptionSpec<Integer> port = parser.accepts("port").withRequiredArg().ofType(Integer.class).defaultsTo(-1);
        OptionSpec<String> rest = parser.nonOptions();
        OptionSet options = parser.parse(new String[0]);
        if (options.has(nogui) || options.has(demo) || options.has("help")) return 1;
        if (!options.valueOf(universe).equals(".")) return 2;
        if (options.valueOf(port) != -1) return 3;
        return options.valuesOf(rest).isEmpty() ? 0 : 4;
    }

    public static void main(String[] args) {
        System.out.println(testParseEmpty());
    }
}
