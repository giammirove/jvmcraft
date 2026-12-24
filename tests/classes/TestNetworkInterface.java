import java.net.*;
import java.util.*;

/** What the system's network interfaces look like; prints the same as another JVM on this machine. */
public class TestNetworkInterface {
    static void show(NetworkInterface n, String indent) throws SocketException {
        byte[] mac = n.getHardwareAddress();
        System.out.println(indent + n + " index " + n.getIndex() + " mtu " + n.getMTU() + (n.isUp() ? " up" : "") + (n.isLoopback() ? " loopback" : "")
            + (n.isPointToPoint() ? " p2p" : "") + (n.supportsMulticast() ? " multicast" : "") + (n.isVirtual() ? " virtual" : "") + " mac " + (mac == null ? "none" : mac.length + " bytes " + Arrays.hashCode(mac)));
        for (InterfaceAddress a : n.getInterfaceAddresses()) System.out.println(indent + "  " + a);
        for (InetAddress a : Collections.list(n.getInetAddresses())) {
            System.out.println(indent + "  " + a.getHostAddress() + " " + n.equals(NetworkInterface.getByInetAddress(a)));
            if (a instanceof Inet6Address six) System.out.println(indent + "  scope " + six.getScopeId() + " " + (six.getScopedInterface() == null ? null : six.getScopedInterface().getName()));
        }
        for (NetworkInterface child : Collections.list(n.getSubInterfaces())) { System.out.println(indent + "  parent " + child.getParent().getName()); show(child, indent + "    "); }
    }

    public static void main(String[] args) throws Exception {
        List<NetworkInterface> all = Collections.list(NetworkInterface.getNetworkInterfaces());
        for (NetworkInterface n : all) {
            show(n, "");
            System.out.println("same by name " + n.equals(NetworkInterface.getByName(n.getName())) + ", by index " + n.equals(NetworkInterface.getByIndex(n.getIndex())));
        }
        System.out.println(NetworkInterface.networkInterfaces().count() == all.size());
        System.out.println(NetworkInterface.getByName("nosuch0") + " " + NetworkInterface.getByName("nosuch0:1") + " " + NetworkInterface.getByIndex(1 << 30));
        System.out.println(NetworkInterface.getByInetAddress(InetAddress.getByName("192.0.2.1")) + " " + NetworkInterface.getByInetAddress(InetAddress.getByName("2001:db8::1")));
        System.out.println(NetworkInterface.getByInetAddress(InetAddress.getByName("::1")));
        for (Runnable bad : new Runnable[] { () -> get(null), () -> byIndex(-1), () -> scoped("fe80::1%nosuch0") }) {
            try { bad.run(); } catch (Throwable e) { System.out.println(e); }
        }
    }
    static void get(String name) { try { NetworkInterface.getByName(name); } catch (SocketException e) { throw new RuntimeException(e); } }
    static void byIndex(int i) { try { NetworkInterface.getByIndex(i); } catch (SocketException e) { throw new RuntimeException(e); } }
    static void scoped(String s) { try { System.out.println(InetAddress.getByName(s)); } catch (UnknownHostException e) { throw new RuntimeException(e); } }
}
