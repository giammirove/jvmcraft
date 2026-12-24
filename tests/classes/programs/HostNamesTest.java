import java.net.*;
import java.util.Arrays;

/** Names and addresses of hosts, and whether they answer. */
public class HostNamesTest {
    interface Code { Object run() throws Exception; }

    static void show(String what, Code code) {
        try {
            Object result = code.run();
            System.out.println(what + ": " + (result instanceof Object[] a ? Arrays.toString(a) : result));
        } catch (Exception e) {
            System.out.println(what + ": " + e);
        }
    }

    public static void main(String[] args) throws Exception {
        show("local", InetAddress::getLocalHost);
        show("local name", () -> InetAddress.getLocalHost().getHostName());
        for (String host : new String[] {"localhost", "127.0.0.1", "::1", "no.such.host.invalid", "a\0b"}) {
            show(host.replace('\0', '?'), () -> InetAddress.getAllByName(host));
        }

        byte[][] addresses = {{127, 0, 0, 1}, {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}};
        NetworkInterface loopback = NetworkInterface.getByInetAddress(InetAddress.getByAddress(addresses[0]));
        for (byte[] bytes : addresses) {
            show("name", () -> InetAddress.getByAddress(bytes).getHostName());
            show("canonical", () -> InetAddress.getByAddress(bytes).getCanonicalHostName());
            show("reachable", () -> InetAddress.getByAddress(bytes).isReachable(1000));
            show("reachable by interface", () -> InetAddress.getByAddress(bytes).isReachable(loopback, 5, 1000));
            show("reachable at once", () -> InetAddress.getByAddress(bytes).isReachable(0));
        }
        // As Minecraft does with the address of a server.
        show("socket", () -> new InetSocketAddress(InetAddress.getByAddress(addresses[0]), 25565).getHostName());
        show("negative", () -> InetAddress.getLoopbackAddress().isReachable(-1));
    }
}
