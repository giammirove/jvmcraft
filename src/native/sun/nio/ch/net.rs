//! Sockets: libnio's Net.c, DatagramChannelImpl.c, NativeSocketAddress.c and NativeThread.c.

use std::mem::{offset_of, size_of};

use color_eyre::eyre::Result;

use super::{IOS_INTERRUPTED, IOS_UNAVAILABLE};
use crate::native::native_args::NativeArgs;
use crate::os_net::{Address, SocketAddress};
use crate::runtime::jvm::{vm, GcRoot, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{errno, error_string, ju4};

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const NET: &str = "sun/nio/ch/Net";
const NATIVE_ADDRESS: &str = "sun/nio/ch/NativeSocketAddress";
const DATAGRAM_CHANNEL: &str = "sun/nio/ch/DatagramChannelImpl";
const NATIVE_THREAD: &str = "sun/nio/ch/NativeThread";
const SOCKET_EXCEPTION: &str = "java/net/SocketException";

const MAX_PACKET_LEN: usize = 65536;

/// handleSocketError: the exception for an error of the system.
fn exception_class(errno: i32) -> &'static str {
    match errno {
        libc::EPROTO => "java/net/ProtocolException",
        libc::ECONNREFUSED | libc::ETIMEDOUT | libc::ENOTCONN => "java/net/ConnectException",
        libc::EHOSTUNREACH => "java/net/NoRouteToHostException",
        libc::EADDRINUSE | libc::EADDRNOTAVAIL | libc::EACCES => "java/net/BindException",
        _ => SOCKET_EXCEPTION,
    }
}

fn constant(value: usize) -> Result<Slot> { Ok(Slot::int(value as i32)) }

/// An option that is a byte: IP_MULTICAST_TTL and IP_MULTICAST_LOOP.
fn is_byte_option(level: i32, option: i32) -> bool { level == libc::IPPROTO_IP && matches!(option, libc::IP_MULTICAST_TTL | libc::IP_MULTICAST_LOOP) }
fn is_linger(level: i32, option: i32) -> bool { level == libc::SOL_SOCKET && option == libc::SO_LINGER }

fn set_option<T>(fd: i32, level: i32, option: i32, value: &T) -> i32 {
    // SAFETY: the system reads that many bytes.
    unsafe { libc::setsockopt(fd, level, option, (&raw const *value).cast(), size_of::<T>() as libc::socklen_t) }
}
fn get_option<T>(fd: i32, level: i32, option: i32, value: &mut T) -> i32 {
    let mut len = size_of::<T>() as libc::socklen_t;
    // SAFETY: it writes at most that many.
    unsafe { libc::getsockopt(fd, level, option, (&raw mut *value).cast(), &mut len) }
}

fn milliseconds(timeout: i64) -> i32 { timeout.clamp(-1, i32::MAX as i64) as i32 }

/// INTERRUPT_SIGNAL
#[cfg(target_os = "linux")]
fn interrupt_signal() -> i32 { libc::SIGRTMAX() - 2 }
#[cfg(not(target_os = "linux"))]
fn interrupt_signal() -> i32 { libc::SIGIO }

impl JavaThread {
    pub(crate) fn lookup_sockets(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            (NET, "initIDs") | (DATAGRAM_CHANNEL, "initIDs") => |_, _, _, _, _| Ok(Slot::NONE),
            (NET, "pollinValue") => |_, _, _, _, _| Ok(Slot::int(libc::POLLIN as i32)),
            (NET, "polloutValue" | "pollconnValue") => |_, _, _, _, _| Ok(Slot::int(libc::POLLOUT as i32)),
            (NET, "pollerrValue") => |_, _, _, _, _| Ok(Slot::int(libc::POLLERR as i32)),
            (NET, "pollhupValue") => |_, _, _, _, _| Ok(Slot::int(libc::POLLHUP as i32)),
            (NET, "pollnvalValue") => |_, _, _, _, _| Ok(Slot::int(libc::POLLNVAL as i32)),
            (NET, "isExclusiveBindAvailable") => |_, _, _, _, _| Ok(Slot::int(-1)),
            // Only on Windows.
            (NET, "shouldShutdownWriteBeforeClose0") => |_, _, _, _, _| Ok(Slot::int(0)),
            (NET, "shouldSetBothIPv4AndIPv6Options0") => |_, _, _, _, _| Ok(Slot::int(cfg!(target_os = "linux") as i32)),
            (NET, "canIPv6SocketJoinIPv4Group0" | "canUseIPv6OptionsWithIPv4LocalAddress0") => |_, _, _, _, _| Ok(Slot::int(1)),
            (NET, "canJoin6WithIPv4Group0") => |_, _, _, _, _| Ok(Slot::int(cfg!(target_os = "macos") as i32)),
            (NET, "isIPv6Available0") => |jt, _, _, _, _| Ok(Slot::int(jt.is_ipv6_available()? as i32)),
            (NET, "isReusePortAvailable0") => |jt, _, _, _, _| {
                let domain = if jt.is_ipv6_available()? { libc::AF_INET6 } else { libc::AF_INET };
                // SAFETY: a socket of its own.
                let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) };
                if fd < 0 { return Ok(Slot::int(0)); }
                let is_available = set_option(fd, libc::SOL_SOCKET, libc::SO_REUSEPORT, &1) == 0;
                // SAFETY: nobody else has it.
                jt.blocking_native(false, || unsafe { libc::close(fd) });
                Ok(Slot::int(is_available as i32))
            },

            (NET, "socket0") => |jt, args, _, _, _| jt.new_socket(args.params[0].as_int() != 0, args.params[1].as_int() != 0, args.params[2].as_int() != 0),
            (NET, "bind0") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let address = jt.socket_address(args.params[3].as_ref(), args.params[4].as_int(), args.params[1].as_int() != 0)?;
                // NET_Bind: 127.x.x.255 isn't allowed.
                if cfg!(target_os = "linux") && !address.is_v6() && u32::from_be_bytes(address.v4_address()) & 0x7f0000ff == 0x7f0000ff {
                    return Err(jt.socket_error(libc::EADDRNOTAVAIL));
                }
                // SAFETY: the address is as long as it says.
                jt.done(unsafe { libc::bind(fd, address.as_ptr(), address.len) })
            },
            (NET, "listen") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                jt.done(unsafe { libc::listen(fd, args.params[1].as_int()) })
            },
            (NET, "connect0") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 1)?;
                let address = jt.socket_address(args.params[2].as_ref(), args.params[3].as_int(), args.params[0].as_int() != 0)?;
                if jt.blocking_native(true, || unsafe { libc::connect(fd, address.as_ptr(), address.len) }) == 0 { return Ok(Slot::int(1)); }
                match errno() {
                    libc::EINPROGRESS => Ok(Slot::int(IOS_UNAVAILABLE)),
                    libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
                    errno => Err(jt.socket_error(errno)),
                }
            },
            (NET, "accept") => |jt, args, _, _, _| jt.accept(args),
            (NET, "shutdown") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let how = match args.params[1].as_int() { 0 => libc::SHUT_RD, 1 => libc::SHUT_WR, _ => libc::SHUT_RDWR };
                if unsafe { libc::shutdown(fd, how) } < 0 && errno() != libc::ENOTCONN { return Err(jt.socket_error(errno())); }
                Ok(Slot::NONE)
            },
            (NET, "localPort") => |jt, args, _, _, _| Ok(Slot::int(jt.name_of_socket(args, libc::getsockname)?.port())),
            (NET, "remotePort") => |jt, args, _, _, _| Ok(Slot::int(jt.name_of_socket(args, libc::getpeername)?.port())),
            (NET, "localInetAddress") => |jt, args, _, _, _| {
                let address = jt.name_of_socket(args, libc::getsockname)?;
                Ok(Slot::obj_ref(jt.new_inet_address(&address)?.get()))
            },
            (NET, "remoteInetAddress") => |jt, args, _, _, _| {
                let address = jt.name_of_socket(args, libc::getpeername)?;
                Ok(Slot::obj_ref(jt.new_inet_address(&address)?.get()))
            },
            (NET, "getIntOption0") => |jt, args, _, _, _| jt.get_int_option(args),
            (NET, "setIntOption0") => |jt, args, _, _, _| jt.set_int_option(args),
            (NET, "available") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let mut count = 0i32;
                while unsafe { libc::ioctl(fd, libc::FIONREAD, &raw mut count) } != 0 {
                    if errno() != libc::EINTR { return Err(jt.socket_error(errno())); }
                }
                Ok(Slot::int(count))
            },
            (NET, "poll") => |jt, args, _, _, _| {
                let mut poll = libc::pollfd { fd: jt.fd(args, 0)?, events: args.params[1].as_int() as i16, revents: 0 };
                let (at, timeout) = (&raw mut poll, milliseconds(args.params[2].as_long()));
                if jt.blocking_native(true, || unsafe { libc::poll(at, 1, timeout) }) >= 0 { return Ok(Slot::int(poll.revents as i32)); }
                if errno() == libc::EINTR { return Ok(Slot::int(0)); }
                Err(jt.socket_error(errno()))
            },
            (NET, "pollConnect") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let mut poll = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                let (at, timeout) = (&raw mut poll, milliseconds(args.params[1].as_long()));
                let result = jt.blocking_native(true, || unsafe { libc::poll(at, 1, timeout) });
                if result == 0 || result < 0 && errno() == libc::EINTR { return Ok(Slot::int(0)); }
                if result < 0 { return Err(jt.io_exception(errno(), "poll failed")); }
                let mut error = 0i32;
                if get_option(fd, libc::SOL_SOCKET, libc::SO_ERROR, &mut error) < 0 { error = errno(); }
                if error == 0 && poll.revents & libc::POLLHUP != 0 { error = libc::ENOTCONN; }
                if error != 0 { return Err(jt.socket_error(error)); }
                Ok(Slot::int(1))
            },
            (NET, "sendOOB") => |jt, args, _, _, _| {
                let (fd, byte) = (jt.fd(args, 0)?, args.params[1].as_int() as u8);
                let n = jt.blocking_native(true, || unsafe { libc::send(fd, (&raw const byte).cast(), 1, libc::MSG_OOB) });
                if n >= 0 { return Ok(Slot::int(n as i32)); }
                match errno() {
                    libc::EAGAIN => Ok(Slot::int(IOS_UNAVAILABLE)),
                    libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
                    errno => Err(jt.io_exception(errno, "Write failed")),
                }
            },

            (NET, "joinOrDrop4") => |jt, args, _, _, _| {
                let (join, fd) = (args.params[0].as_int() != 0, jt.fd(args, 1)?);
                let [group, interface, source] = [2, 3, 4].map(|i| libc::in_addr { s_addr: (args.params[i].as_int() as u32).to_be() });
                let result = if source.s_addr == 0 {
                    let option = if join { libc::IP_ADD_MEMBERSHIP } else { libc::IP_DROP_MEMBERSHIP };
                    set_option(fd, libc::IPPROTO_IP, option, &libc::ip_mreq { imr_multiaddr: group, imr_interface: interface })
                } else {
                    let option = if join { libc::IP_ADD_SOURCE_MEMBERSHIP } else { libc::IP_DROP_SOURCE_MEMBERSHIP };
                    set_option(fd, libc::IPPROTO_IP, option, &libc::ip_mreq_source { imr_multiaddr: group, imr_interface: interface, imr_sourceaddr: source })
                };
                jt.membership(result, join, Some("setsockopt failed"))
            },
            #[cfg(target_os = "linux")]
            (NET, "blockOrUnblock4") => |jt, args, _, _, _| {
                let (block, fd) = (args.params[0].as_int() != 0, jt.fd(args, 1)?);
                let [group, interface, source] = [2, 3, 4].map(|i| libc::in_addr { s_addr: (args.params[i].as_int() as u32).to_be() });
                let option = if block { libc::IP_BLOCK_SOURCE } else { libc::IP_UNBLOCK_SOURCE };
                let result = set_option(fd, libc::IPPROTO_IP, option, &libc::ip_mreq_source { imr_multiaddr: group, imr_interface: interface, imr_sourceaddr: source });
                jt.membership(result, block, None)
            },
            #[cfg(target_os = "linux")]
            (NET, "joinOrDrop6") => |jt, args, _, _, _| {
                let (join, fd) = (args.params[0].as_int() != 0, jt.fd(args, 1)?);
                let result = if args.params[4].as_ref() == 0 {
                    let option = if join { libc::IPV6_ADD_MEMBERSHIP } else { libc::IPV6_DROP_MEMBERSHIP };
                    let group = libc::in6_addr { s6_addr: jt.address_bytes(args.params[2].as_ref())? };
                    set_option(fd, libc::IPPROTO_IPV6, option, &libc::ipv6_mreq { ipv6mr_multiaddr: group, ipv6mr_interface: args.params[3].as_int() as u32 })
                } else {
                    let request = jt.group_source(args)?;
                    set_option(fd, libc::IPPROTO_IPV6, if join { MCAST_JOIN_SOURCE_GROUP } else { MCAST_LEAVE_SOURCE_GROUP }, &request)
                };
                jt.membership(result, join, Some("setsockopt failed"))
            },
            #[cfg(target_os = "linux")]
            (NET, "blockOrUnblock6") => |jt, args, _, _, _| {
                let (block, fd) = (args.params[0].as_int() != 0, jt.fd(args, 1)?);
                let request = jt.group_source(args)?;
                let result = set_option(fd, libc::IPPROTO_IPV6, if block { MCAST_BLOCK_SOURCE } else { MCAST_UNBLOCK_SOURCE }, &request);
                jt.membership(result, block, None)
            },
            (NET, "setInterface4") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                jt.done(set_option(fd, libc::IPPROTO_IP, libc::IP_MULTICAST_IF, &(args.params[1].as_int() as u32).to_be()))
            },
            (NET, "getInterface4") => |jt, args, _, _, _| {
                let (fd, mut address) = (jt.fd(args, 0)?, 0u32);
                jt.done(get_option(fd, libc::IPPROTO_IP, libc::IP_MULTICAST_IF, &mut address))?;
                Ok(Slot::int(u32::from_be(address) as i32))
            },
            (NET, "setInterface6") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                jt.done(set_option(fd, libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_IF, &args.params[1].as_int()))
            },
            (NET, "getInterface6") => |jt, args, _, _, _| {
                let (fd, mut index) = (jt.fd(args, 0)?, 0i32);
                jt.done(get_option(fd, libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_IF, &mut index))?;
                Ok(Slot::int(index))
            },

            (NATIVE_ADDRESS, "AFINET") => |_, _, _, _, _| Ok(Slot::int(libc::AF_INET)),
            (NATIVE_ADDRESS, "AFINET6") => |_, _, _, _, _| Ok(Slot::int(libc::AF_INET6)),
            (NATIVE_ADDRESS, "sizeofSockAddr4") => |_, _, _, _, _| constant(size_of::<libc::sockaddr_in>()),
            (NATIVE_ADDRESS, "sizeofSockAddr6") => |_, _, _, _, _| constant(size_of::<libc::sockaddr_in6>()),
            (NATIVE_ADDRESS, "sizeofFamily") => |_, _, _, _, _| constant(size_of::<libc::sa_family_t>()),
            (NATIVE_ADDRESS, "offsetFamily") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr, sa_family)),
            (NATIVE_ADDRESS, "offsetSin4Port") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in, sin_port)),
            (NATIVE_ADDRESS, "offsetSin4Addr") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in, sin_addr)),
            (NATIVE_ADDRESS, "offsetSin6Port") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in6, sin6_port)),
            (NATIVE_ADDRESS, "offsetSin6Addr") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in6, sin6_addr)),
            (NATIVE_ADDRESS, "offsetSin6ScopeId") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in6, sin6_scope_id)),
            (NATIVE_ADDRESS, "offsetSin6FlowInfo") => |_, _, _, _, _| constant(offset_of!(libc::sockaddr_in6, sin6_flowinfo)),

            (DATAGRAM_CHANNEL, "disconnect0") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                #[cfg(target_os = "macos")]
                let result = unsafe { libc::disconnectx(fd, libc::SAE_ASSOCID_ANY, libc::SAE_CONNID_ANY) };
                #[cfg(not(target_os = "macos"))]
                let result = {
                    let address = SocketAddress::empty();
                    let len = if args.params[1].as_int() != 0 { size_of::<libc::sockaddr_in6>() } else { size_of::<libc::sockaddr_in>() };
                    // AF_UNSPEC is 0. It doesn't wait.
                    jt.blocking_native(false, || unsafe { libc::connect(fd, address.as_ptr(), len as libc::socklen_t) })
                };
                jt.done(result)
            },
            (DATAGRAM_CHANNEL, "receive0") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let (buffer, len) = (args.params[1].as_long() as *mut libc::c_void, (args.params[2].as_int() as usize).min(MAX_PACKET_LEN));
                let (sender, is_connected) = (args.params[3].as_long() as *mut libc::sockaddr, args.params[4].as_int() != 0);
                loop {
                    let mut sender_len = size_of::<libc::sockaddr_in6>() as libc::socklen_t;
                    let at = &raw mut sender_len;
                    let n = jt.blocking_native(true, || unsafe { libc::recvfrom(fd, buffer, len, 0, sender, at) });
                    if n >= 0 { return Ok(Slot::int(n as i32)); }
                    // What another packet of this socket met isn't about this one.
                    if errno() != libc::ECONNREFUSED || is_connected { return jt.datagram_error(errno()); }
                }
            },
            (DATAGRAM_CHANNEL, "send0") => |jt, args, _, _, _| {
                let fd = jt.fd(args, 0)?;
                let (buffer, len) = (args.params[1].as_long() as *const libc::c_void, (args.params[2].as_int() as usize).min(MAX_PACKET_LEN));
                let (target, target_len) = (args.params[3].as_long() as *const libc::sockaddr, args.params[4].as_int() as libc::socklen_t);
                let n = jt.blocking_native(true, || unsafe { libc::sendto(fd, buffer, len, 0, target, target_len) });
                if n >= 0 { return Ok(Slot::int(n as i32)); }
                jt.datagram_error(errno())
            },

            (NATIVE_THREAD, "init") => |jt, _, _, _, _| {
                extern "C" fn nothing(_: i32) {}
                // SAFETY: zeros are a valid sigaction: no flags, so that system calls end with EINTR.
                let result = unsafe {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_sigaction = nothing as extern "C" fn(i32) as usize;
                    libc::sigaction(interrupt_signal(), &action, std::ptr::null_mut())
                };
                if result < 0 { return Err(jt.io_exception(errno(), "sigaction")); }
                Ok(Slot::NONE)
            },
            // The Linux libnio of 25 says no: threads are signalled after the descriptor is replaced.
            (NATIVE_THREAD, "supportPendingSignals0") => |_, _, _, _, _| Ok(Slot::int(!cfg!(target_os = "linux") as i32)),
            (NATIVE_THREAD, "current0") => |_, _, _, _, _| Ok(Slot::long(unsafe { libc::pthread_self() } as i64)),
            (NATIVE_THREAD, "signal0") => |jt, args, _, _, _| {
                // SAFETY: the class library only signals threads that are in a call that it tracks.
                match unsafe { libc::pthread_kill(args.params[0].as_long() as libc::pthread_t, interrupt_signal()) } {
                    0 => Ok(Slot::NONE),
                    libc::ESRCH if cfg!(target_os = "macos") => Ok(Slot::NONE),
                    errno => Err(jt.io_exception(errno, "Thread signal failed")),
                }
            },
            _ => return None,
        })
    }

    /// The descriptor in a FileDescriptor.
    pub(crate) fn fd(&mut self, args: &NativeArgs, parameter: usize) -> Result<i32> {
        Ok(vm!(self, heap).get_obj_view(args.params[parameter].as_ref())?.get_field("fd")?.as_int())
    }

    fn socket_error(&mut self, errno: i32) -> color_eyre::Report {
        self.alloc_exception_msg(exception_class(errno), &error_string(errno)).into()
    }

    /// For calls that return -1 when they fail.
    fn done(&mut self, result: i32) -> Result<Slot> { if result < 0 { Err(self.socket_error(errno())) } else { Ok(Slot::NONE) } }

    fn datagram_error(&mut self, errno: i32) -> Result<Slot> {
        match errno {
            libc::EAGAIN => Ok(Slot::int(IOS_UNAVAILABLE)),
            libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
            libc::ECONNREFUSED => Err(self.alloc_exception("java/net/PortUnreachableException").into()),
            errno => Err(self.socket_error(errno)),
        }
    }

    /// After joining, leaving or blocking a group. Not every system can do each.
    fn membership(&mut self, result: i32, is_join: bool, message: Option<&str>) -> Result<Slot> {
        if result >= 0 { return Ok(Slot::int(0)); }
        let errno = errno();
        if is_join && matches!(errno, libc::ENOPROTOOPT | libc::EOPNOTSUPP) { return Ok(Slot::int(IOS_UNAVAILABLE)); }
        let Some(message) = message else { return Err(self.socket_error(errno)) };
        Err(self.alloc_exception_msg(exception_class(errno), &format!("{} ({message})", error_string(errno))).into())
    }

    fn new_socket(&mut self, prefer_ipv6: bool, is_stream: bool, reuse: bool) -> Result<Slot> {
        let domain = if prefer_ipv6 && self.is_ipv6_available()? { libc::AF_INET6 } else { libc::AF_INET };
        // SAFETY: no preconditions.
        let fd = unsafe { libc::socket(domain, if is_stream { libc::SOCK_STREAM } else { libc::SOCK_DGRAM }, 0) };
        if fd < 0 { return Err(self.socket_error(errno())); }

        let mut options = vec![];
        // For IPv4 too.
        if domain == libc::AF_INET6 && crate::os_net::is_ipv4_supported() { options.push((libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, 0, false)); }
        if reuse { options.push((libc::SOL_SOCKET, libc::SO_REUSEADDR, 1, false)); }
        #[cfg(target_os = "linux")]
        if !is_stream {
            // Only packets of groups that this socket joined. An old kernel may not know the option.
            let level = if domain == libc::AF_INET6 { libc::IPPROTO_IPV6 } else { libc::IPPROTO_IP };
            options.push((level, libc::IP_MULTICAST_ALL, 0, true));
            if domain == libc::AF_INET6 {
                options.push((libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_HOPS, 1, false));
                options.push((libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_ALL, 0, true));
            }
        }
        for (level, option, value, may_be_unknown) in options {
            if set_option(fd, level, option, &value) >= 0 || may_be_unknown && errno() == libc::ENOPROTOOPT { continue; }
            let message = error_string(errno());
            // SAFETY: nobody else has it.
            self.blocking_native(false, || unsafe { libc::close(fd) });
            return Err(self.alloc_exception_msg(SOCKET_EXCEPTION, &message).into());
        }
        Ok(Slot::int(fd))
    }

    fn accept(&mut self, args: &NativeArgs) -> Result<Slot> {
        let fd = self.fd(args, 0)?;
        let (new_fd, addresses) = (self.gc_root(args.params[1].as_ref()), self.gc_root(args.params[2].as_ref()));
        let (accepted, address) = loop {
            let accepted = self.blocking_native(true, || SocketAddress::from_call(|address, len| unsafe { libc::accept(fd, address, len) }));
            if accepted.0 >= 0 || errno() != libc::ECONNABORTED { break accepted; }
        };
        if accepted < 0 {
            return match errno() {
                libc::EAGAIN => Ok(Slot::int(IOS_UNAVAILABLE)),
                libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
                errno => Err(self.io_exception(errno, "Accept failed")),
            };
        }
        vm!(self, heap).get_obj_view(new_fd.get())?.put_field("fd", Slot::int(accepted))?;

        let remote = self.new_inet_address(&address)?;
        let object = self.new_instance("java/net/InetSocketAddress")?;
        let object = self.gc_root(object);
        self.call_and_resolve_method("java/net/InetSocketAddress", "<init>", "(Ljava/net/InetAddress;I)V",
            &[Slot::obj_ref(object.get()), Slot::obj_ref(remote.get()), Slot::int(address.port())])?;
        self.check_pending()?;
        self.set_element(&addresses, 0, &object)?;
        Ok(Slot::int(1))
    }

    fn name_of_socket(&mut self, args: &NativeArgs, call: unsafe extern "C" fn(i32, *mut libc::sockaddr, *mut libc::socklen_t) -> i32) -> Result<SocketAddress> {
        let fd = self.fd(args, 0)?;
        // SAFETY: getsockname or getpeername.
        let (result, address) = SocketAddress::from_call(|address, len| unsafe { call(fd, address, len) });
        self.done(result)?;
        Ok(address)
    }

    /// NET_InetAddressToSockaddr
    fn socket_address(&mut self, address: ju4, port: i32, is_ipv4_mapped: bool) -> Result<SocketAddress> {
        let (port, is_ipv6_available) = (port as u16, self.is_ipv6_available()?);
        Ok(match self.inet_address(address)? {
            Address::V4 { address, .. } if is_ipv6_available && is_ipv4_mapped => {
                let mut mapped = [0; 16];
                // For all addresses of this computer that of IPv6 is preferred.
                if address != [0; 4] { mapped[10..12].fill(0xff); mapped[12..].copy_from_slice(&address); }
                SocketAddress::v6(mapped, 0, port)
            }
            Address::V4 { address, .. } => SocketAddress::v4(address, port),
            Address::V6 { address, scope } if is_ipv6_available => SocketAddress::v6(address, scope, port),
            Address::V6 { .. } => return Err(self.alloc_exception_msg(SOCKET_EXCEPTION, "Protocol family unavailable").into()),
        })
    }

    /// NET_SockaddrToInetAddress
    fn new_inet_address(&mut self, address: &SocketAddress) -> Result<GcRoot> {
        if !address.is_v6() { return self.new_inet4_address(address.v4_address()); }
        let bytes = address.bytes.sin6_addr.s6_addr;
        match std::net::Ipv6Addr::from(bytes).to_ipv4_mapped() {
            Some(v4) => self.new_inet4_address(v4.octets()),
            None => self.new_inet6_address(bytes, address.bytes.sin6_scope_id, None),
        }
    }

    #[cfg(target_os = "linux")]
    fn address_bytes(&mut self, array: ju4) -> Result<[u8; 16]> {
        let array = vm!(self, heap).get_array_view(array)?;
        Ok(std::array::from_fn(|i| array.bytes()[i]))
    }

    /// initGroupSourceReq
    #[cfg(target_os = "linux")]
    fn group_source(&mut self, args: &NativeArgs) -> Result<GroupSource> {
        let [group, source] = [args.params[2], args.params[4]].map(|array| self.address_bytes(array.as_ref()));
        let storage = |address| Storage { address: SocketAddress::v6(address, 0, 0).bytes, rest: [0; 100] };
        Ok(GroupSource { interface: args.params[3].as_int() as u32, group: storage(group?), source: storage(source?) })
    }

    fn get_int_option(&mut self, args: &NativeArgs) -> Result<Slot> {
        let (fd, needs_conversion) = (self.fd(args, 0)?, args.params[1].as_int() != 0);
        let (level, option) = (args.params[2].as_int(), args.params[3].as_int());
        let (result, value) = if is_byte_option(level, option) {
            let mut value = 0u8;
            (get_option(fd, level, option, &mut value), value as i32)
        } else if is_linger(level, option) {
            let mut value = libc::linger { l_onoff: 0, l_linger: 0 };
            (get_option(fd, level, option, &mut value), if value.l_onoff != 0 { value.l_linger } else { -1 })
        } else {
            let mut value = 0i32;
            let result = get_option(fd, level, option, &mut value);
            // Linux says twice what was asked for.
            let is_doubled = cfg!(target_os = "linux") && needs_conversion && level == libc::SOL_SOCKET && matches!(option, libc::SO_SNDBUF | libc::SO_RCVBUF);
            (result, if is_doubled { value / 2 } else { value })
        };
        if result < 0 { return Err(self.alloc_exception_msg(SOCKET_EXCEPTION, &error_string(errno())).into()); }
        Ok(Slot::int(value))
    }

    fn set_int_option(&mut self, args: &NativeArgs) -> Result<Slot> {
        let (fd, needs_conversion) = (self.fd(args, 0)?, args.params[1].as_int() != 0);
        let (level, option, mut value) = (args.params[2].as_int(), args.params[3].as_int(), args.params[4].as_int());
        let result = if is_byte_option(level, option) {
            set_option(fd, level, option, &(value as u8))
        } else if is_linger(level, option) {
            set_option(fd, level, option, &libc::linger { l_onoff: (value >= 0) as i32, l_linger: value.max(0) })
        } else {
            // NET_SetSockOpt
            let is_tos = needs_conversion && level == libc::IPPROTO_IP && option == libc::IP_TOS;
            #[cfg(target_os = "linux")]
            let is_ok = !is_tos || !self.is_ipv6_available()? || {
                const IPV6_FLOWINFO_SEND: i32 = 33;
                set_option(fd, libc::IPPROTO_IPV6, IPV6_FLOWINFO_SEND, &1) >= 0
                    && set_option(fd, libc::IPPROTO_IPV6, libc::IPV6_TCLASS, &value) >= 0
            };
            #[cfg(not(target_os = "linux"))]
            let is_ok = true;
            // IPTOS_TOS_MASK and IPTOS_PREC_MASK
            if is_tos { value &= 0x1e | 0xe0; }
            if cfg!(target_os = "linux") && needs_conversion && level == libc::SOL_SOCKET && option == libc::SO_RCVBUF { value = value.max(1024); }
            if is_ok { set_option(fd, level, option, &value) } else { -1 }
        };
        if result < 0 { return Err(self.alloc_exception_msg(SOCKET_EXCEPTION, &error_string(errno())).into()); }
        Ok(Slot::NONE)
    }
}

/// group_source_req, which libc doesn't have, with two sockaddr_storage.
#[cfg(target_os = "linux")]
#[repr(C)]
struct GroupSource { interface: u32, group: Storage, source: Storage }
#[cfg(target_os = "linux")]
#[repr(C, align(8))]
struct Storage { address: libc::sockaddr_in6, rest: [u8; 100] }
#[cfg(target_os = "linux")]
const _: () = assert!(size_of::<Storage>() == size_of::<libc::sockaddr_storage>());

#[cfg(target_os = "linux")]
const MCAST_BLOCK_SOURCE: i32 = 43;
#[cfg(target_os = "linux")]
const MCAST_UNBLOCK_SOURCE: i32 = 44;
#[cfg(target_os = "linux")]
const MCAST_JOIN_SOURCE_GROUP: i32 = 46;
#[cfg(target_os = "linux")]
const MCAST_LEAVE_SOURCE_GROUP: i32 = 47;
