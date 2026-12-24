import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.TimeUnit;

/** Processes. tests/class_library.rs compares with HotSpot. */
public class TestProcesses {
    static final ProcessHandle SELF = ProcessHandle.current();

    /** What a process prints, its errors and its exit code. */
    static String read(Process p) throws Exception {
        String out = new String(p.getInputStream().readAllBytes()).trim(), err = new String(p.getErrorStream().readAllBytes()).trim();
        return out.replace('\n', ',') + "|" + err + "|" + p.waitFor();
    }

    static Process sh(String command) throws Exception { return new ProcessBuilder("sh", "-c", command).start(); }

    static String exitCodes() throws Exception {
        StringBuilder s = new StringBuilder();
        for (String c : new String[] {"exit 3", "kill -9 $$", "kill -15 $$", "echo out; echo err >&2", "cat; exit 5"}) {
            Process p = sh(c);
            try (var in = p.getOutputStream()) { in.write("in".getBytes()); } catch (IOException e) { /* it has ended */ }
            s.append(read(p)).append(' ').append(p.exitValue()).append(p.isAlive()).append("; ");
        }
        Process[] many = new Process[40];
        for (int i = 0; i < many.length; i++) many[i] = sh("exit " + i);
        int sum = 0;
        for (Process p : many) sum += p.waitFor();
        return s.append(sum).toString();
    }

    static String handles() throws Exception {
        Process p = new ProcessBuilder("sleep", "100").start();
        boolean ended = p.waitFor(50, TimeUnit.MILLISECONDS);
        ProcessHandle h = p.toHandle();
        ProcessHandle.Info i = h.info();
        long age = System.currentTimeMillis() - i.startInstant().get().toEpochMilli();
        String s = ended + " " + h.isAlive() + " " + i.command().isPresent() + " " + Arrays.toString(i.arguments().get()) + " "
            + i.commandLine().get().endsWith("sleep 100") + " " + (i.user().isPresent() && i.user().equals(SELF.info().user())) + " "
            + (Math.abs(age) < 60_000) + " " + i.totalCpuDuration().isPresent() + "; " + SELF.children().anyMatch(h::equals) + " "
            + h.parent().get().equals(SELF) + " " + h.children().count() + " " + ProcessHandle.allProcesses().anyMatch(SELF::equals) + "; ";
        p.destroyForcibly();
        return s + p.waitFor() + " " + p.onExit().get().exitValue() + " " + h.isAlive() + " " + h.destroy() + " "
            + ProcessHandle.of(1).isPresent() + " " + ProcessHandle.of(999_999_999).isPresent();
    }

    static String errors() {
        StringBuilder s = new StringBuilder();
        for (ProcessBuilder b : new ProcessBuilder[] {new ProcessBuilder("/no/such"), new ProcessBuilder("nosuch"), new ProcessBuilder("/tmp"),
                new ProcessBuilder(""), new ProcessBuilder("ls").directory(new File("/no/dir"))}) {
            try { b.start(); s.append("started\n"); } catch (IOException e) { s.append(e.getMessage()).append('\n'); }
        }
        return s.toString();
    }

    static String environment() throws Exception {
        ProcessBuilder b = new ProcessBuilder("sh", "-c", "echo out; echo err >&2; pwd; echo \"$X-$HOME-$#-$1-$2\"", "sh", "", "\u00e9 b");
        b.redirectErrorStream(true).directory(new File("/")).environment().clear();
        b.environment().put("X", "y=z");
        ProcessBuilder env = new ProcessBuilder("env");
        env.environment().clear();
        env.environment().put("A", "1");
        return read(b.start()) + "; " + read(env.start());
    }

    static String redirects() throws Exception {
        Path f = Files.createTempFile("process", null), g = Files.createTempFile("process", null);
        try {
            Files.writeString(f, "echo script $1\n");
            ProcessBuilder b = new ProcessBuilder("sh", "-c", "cat; echo e >&2").redirectInput(f.toFile())
                .redirectOutput(ProcessBuilder.Redirect.appendTo(g.toFile()));
            String s = read(b.start()) + " " + read(b.start()) + " " + Files.readString(g).replace('\n', ',') + "; ";
            // Without "#!" it is for the shell.
            f.toFile().setExecutable(true);
            ProcessBuilder script = new ProcessBuilder(f.toString(), "arg");
            script.environment();
            s += read(script.start()) + "; ";
            List<Process> pipeline = ProcessBuilder.startPipeline(List.of(new ProcessBuilder("echo", "b\na"), new ProcessBuilder("sort")));
            return s + read(pipeline.get(1));
        } finally {
            Files.delete(f);
            Files.delete(g);
        }
    }

    public static void main(String[] args) throws Exception {
        System.out.println(exitCodes() + "\n" + handles() + "\n" + errors() + environment() + "\n" + redirects());
    }
}
