import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.channels.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;

/** Datagrams, groups, IPv6, what fails, and closing a socket that another thread waits for. */
public class UdpTest {
    static void fails(String what, Callable<?> call) {
        try { System.out.println(what + ": " + call.call()); } catch (Exception e) { System.out.println(what + ": " + e); }
    }
    static String text(DatagramPacket packet) { return new String(packet.getData(), 0, packet.getLength(), StandardCharsets.UTF_8); }
    static DatagramPacket packet(String text, SocketAddress to) { byte[] bytes = text.getBytes(StandardCharsets.UTF_8); return new DatagramPacket(bytes, bytes.length, to); }

    static void exchange(InetAddress address) throws Exception {
        try (DatagramSocket a = new DatagramSocket(0, address); DatagramSocket b = new DatagramSocket(0, address)) {
            a.setSoTimeout(5000);
            b.setSoTimeout(5000);
            a.send(packet("hello", b.getLocalSocketAddress()));
            DatagramPacket got = new DatagramPacket(new byte[100], 100);
            b.receive(got);
            System.out.println(text(got) + " " + got.getSocketAddress().equals(a.getLocalSocketAddress()) + " " + got.getAddress());
            b.connect(got.getSocketAddress());
            b.send(packet("back", got.getSocketAddress()));
            a.receive(got);
            System.out.println(text(got) + " " + b.isConnected() + " " + b.getInetAddress());
            b.disconnect();
            a.setSoTimeout(20);
            fails("nothing more", () -> { a.receive(got); return text(got); });
        }
    }

    static void group() throws Exception {
        InetAddress group = InetAddress.getByName("224.0.2.61");
        NetworkInterface loopback = NetworkInterface.getByInetAddress(InetAddress.getByName("127.0.0.1"));
        try (MulticastSocket in = new MulticastSocket(0); MulticastSocket out = new MulticastSocket()) {
            in.setSoTimeout(5000);
            in.joinGroup(new InetSocketAddress(group, 0), loopback);
            fails("twice", () -> { in.joinGroup(new InetSocketAddress(group, 0), loopback); return "joined"; });
            out.setNetworkInterface(loopback);
            System.out.println(out.getNetworkInterface().equals(loopback));
            out.setTimeToLive(3);
            System.out.println(out.getTimeToLive() + " " + out.getOption(StandardSocketOptions.IP_MULTICAST_LOOP));
            out.send(packet("to the group", new InetSocketAddress(group, in.getLocalPort())));
            DatagramPacket got = new DatagramPacket(new byte[100], 100);
            in.receive(got);
            System.out.println(text(got));
            in.leaveGroup(new InetSocketAddress(group, 0), loopback);
        }
        // As a game looks for others in the local network.
        try (MulticastSocket any = new MulticastSocket(0)) { any.joinGroup(group); any.leaveGroup(group); System.out.println("joined"); }
    }

    static void channels(InetAddress address) throws Exception {
        try (DatagramChannel a = DatagramChannel.open().bind(new InetSocketAddress(address, 0)); DatagramChannel b = DatagramChannel.open().bind(new InetSocketAddress(address, 0));
             Selector selector = Selector.open()) {
            a.connect(b.getLocalAddress());
            b.connect(a.getLocalAddress());
            System.out.println(a.write(new ByteBuffer[] { ByteBuffer.wrap("one ".getBytes()), ByteBuffer.wrap("two".getBytes()) }));
            b.configureBlocking(false).register(selector, SelectionKey.OP_READ);
            System.out.println(selector.select(5000));
            ByteBuffer first = ByteBuffer.allocate(5), second = ByteBuffer.allocateDirect(5);
            System.out.println(b.read(new ByteBuffer[] { first, second }) + " " + new String(first.array()) + " " + second.position());
            System.out.println(b.read(ByteBuffer.allocate(5)));
        }
        DatagramChannel gone = DatagramChannel.open().bind(new InetSocketAddress(address, 0));
        SocketAddress nobody = gone.getLocalAddress();
        gone.close();
        try (DatagramChannel a = DatagramChannel.open()) {
            a.connect(nobody);
            a.write(ByteBuffer.wrap(new byte[1]));
            Thread.sleep(50);
            fails("nobody", () -> a.read(ByteBuffer.allocate(1)));
        }
    }

    /** What a waiting thread gets when another closes its socket. */
    static void closed(String what, Closeable socket, Callable<?> wait) throws Exception {
        Thread waiting = new Thread(() -> fails(what, wait));
        waiting.start();
        Thread.sleep(150);
        socket.close();
        waiting.join(5000);
        if (waiting.isAlive()) { System.out.println(what + " still waits"); System.exit(1); }
    }

    static void tcp(InetAddress address) throws Exception {
        int port;
        try (ServerSocket server = new ServerSocket(0, 5, address); Socket client = new Socket(address, server.getLocalPort()); Socket other = server.accept()) {
            port = server.getLocalPort();
            System.out.println(other.getInetAddress() + " " + client.getInetAddress() + " " + (other.getPort() == client.getLocalPort()));
            fails("bind", () -> new ServerSocket(port, 5, address));
            client.setSoLinger(true, 7);
            client.setTcpNoDelay(true);
            client.setReceiveBufferSize(20000);
            System.out.println(client.getSoLinger() + " " + client.getTcpNoDelay() + " " + client.getReceiveBufferSize());
            closed("read", client, () -> client.getInputStream().read());
            closed("accept", server, server::accept);
        }
        fails("refused", () -> new Socket(address, port));
        fails("refused channel", () -> SocketChannel.open(new InetSocketAddress(address, port)));
    }

    public static void main(String[] args) throws Exception {
        for (String name : new String[] { "127.0.0.1", "::1" }) {
            InetAddress address = InetAddress.getByName(name);
            exchange(address);
            channels(address);
            tcp(address);
        }
        group();
        DatagramSocket socket = new DatagramSocket();
        System.out.println(socket.getLocalAddress());
        closed("receive", socket, () -> { socket.receive(new DatagramPacket(new byte[1], 1)); return "received"; });
        DatagramChannel channel = DatagramChannel.open();
        closed("channel", channel, () -> channel.receive(ByteBuffer.allocate(1)));
    }
}
