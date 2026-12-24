//! What java.net asks the system: libnet's net_util_md.c, Inet4AddressImpl.c, Inet6AddressImpl.c and
//! NetworkInterface.c without the Java part. All of it runs in native code
//! (`JavaThread::blocking_native`).

#[cfg(any(target_os = "linux", target_os = "emscripten"))]
mod interfaces;

use std::ffi::{c_char, CStr};
use std::io::Error;
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(any(target_os = "linux", target_os = "emscripten"))]
pub(crate) use interfaces::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Address {
    V4 { address: [u8; 4], broadcast: Option<[u8; 4]> },
    V6 { address: [u8; 16], scope: u32 },
}

/// SOCKETADDRESS, which has room for both kinds: sin6_family is where sin_family is.
#[derive(Clone, Copy)]
pub(crate) struct SocketAddress { pub(crate) bytes: libc::sockaddr_in6, pub(crate) len: libc::socklen_t }

impl SocketAddress {
    pub(crate) fn empty() -> SocketAddress {
        // SAFETY: only numbers.
        SocketAddress { bytes: unsafe { std::mem::zeroed() }, len: size_of::<libc::sockaddr_in6>() as libc::socklen_t }
    }

    pub(crate) fn v4(address: [u8; 4], port: u16) -> SocketAddress {
        let mut this = Self::empty();
        this.len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        // SAFETY: a sockaddr_in is smaller, and aligned as this.
        let v4 = unsafe { &mut *(&raw mut this.bytes).cast::<libc::sockaddr_in>() };
        #[cfg(target_os = "macos")] { v4.sin_len = this.len as u8; }
        v4.sin_family = libc::AF_INET as _;
        v4.sin_port = port.to_be();
        v4.sin_addr.s_addr = u32::from_ne_bytes(address);
        this
    }

    pub(crate) fn v6(address: [u8; 16], scope: u32, port: u16) -> SocketAddress {
        let mut this = Self::empty();
        #[cfg(target_os = "macos")] { this.bytes.sin6_len = this.len as u8; }
        this.bytes.sin6_family = libc::AF_INET6 as _;
        this.bytes.sin6_port = port.to_be();
        this.bytes.sin6_addr.s6_addr = address;
        this.bytes.sin6_scope_id = scope;
        this
    }

    pub(crate) fn as_ptr(&self) -> *const libc::sockaddr { (&raw const self.bytes).cast() }
    pub(crate) fn is_v6(&self) -> bool { self.bytes.sin6_family as i32 == libc::AF_INET6 }
    /// It is at the same place in both.
    pub(crate) fn port(&self) -> i32 { u16::from_be(self.bytes.sin6_port) as i32 }
    pub(crate) fn v4_address(&self) -> [u8; 4] {
        // SAFETY: as in `v4`.
        unsafe { (*self.as_ptr().cast::<libc::sockaddr_in>()).sin_addr.s_addr }.to_ne_bytes()
    }

    /// From getsockname, getpeername or accept: the address, if `call` doesn't return -1.
    pub(crate) fn from_call(call: impl FnOnce(*mut libc::sockaddr, *mut libc::socklen_t) -> i32) -> (i32, SocketAddress) {
        let mut this = Self::empty();
        let result = call((&raw mut this.bytes).cast(), &raw mut this.len);
        (result, this)
    }
}

fn socket(family: i32, kind: i32) -> std::io::Result<OwnedFd> {
    // SAFETY: a new descriptor, which nobody else has.
    unsafe {
        let fd = libc::socket(family, kind, 0);
        if fd < 0 { Err(Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd)) }
    }
}

/// IPv4_supported
pub(crate) fn is_ipv4_supported() -> bool { socket(libc::AF_INET, libc::SOCK_STREAM).is_ok() }

/// IPv6_supported: there are such sockets, and an interface has such an address.
pub(crate) fn is_ipv6_supported() -> bool {
    socket(libc::AF_INET6, libc::SOCK_STREAM).is_ok()
        && (cfg!(not(target_os = "linux")) || std::fs::read("/proc/net/if_inet6").is_ok_and(|text| !text.is_empty()))
}

/// gethostname
pub(crate) fn local_host_name() -> String {
    let mut name = [0u8; libc::NI_MAXHOST as usize + 1];
    // SAFETY: the last byte stays zero.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) } != 0 { return "localhost".into(); }
    text(&name)
}

fn text(bytes: &[u8]) -> String { CStr::from_bytes_until_nul(bytes).unwrap_or_default().to_string_lossy().into_owned() }

/// The addresses of a host, each once, in the order of the system. Or the text of the error.
pub(crate) fn addresses_of(host: &CStr, family: i32) -> Result<Vec<Address>, String> {
    // SAFETY: the list is read before it is freed, and each address is of its family.
    unsafe {
        let mut hints: libc::addrinfo = std::mem::zeroed();
        hints.ai_flags = libc::AI_CANONNAME;
        hints.ai_family = family;
        let mut list = std::ptr::null_mut();
        let error = libc::getaddrinfo(host.as_ptr(), std::ptr::null(), &hints, &mut list);
        if error != 0 { return Err(CStr::from_ptr(libc::gai_strerror(error)).to_string_lossy().into_owned()); }

        let mut all: Vec<Address> = vec![];
        let mut at = list;
        while let Some(info) = at.as_ref() {
            let (found, is_known) = match info.ai_family {
                libc::AF_INET => {
                    let address = (*info.ai_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr.to_ne_bytes();
                    (Some(Address::V4 { address, broadcast: None }), all.iter().any(|a| matches!(a, Address::V4 { address: b, .. } if *b == address)))
                }
                libc::AF_INET6 => {
                    let v6 = &*info.ai_addr.cast::<libc::sockaddr_in6>();
                    let address = v6.sin6_addr.s6_addr;
                    (Some(Address::V6 { address, scope: v6.sin6_scope_id }), all.iter().any(|a| matches!(a, Address::V6 { address: b, .. } if *b == address)))
                }
                _ => (None, false),
            };
            if !is_known { all.extend(found); }
            at = info.ai_next;
        }
        libc::freeaddrinfo(list);
        Ok(all)
    }
}

/// getHostByAddr
pub(crate) fn host_name_of(address: &SocketAddress) -> Option<String> {
    let mut host = [0 as c_char; libc::NI_MAXHOST as usize + 1];
    // SAFETY: it writes a string into this array.
    let error = unsafe {
        libc::getnameinfo(address.as_ptr(), address.len, host.as_mut_ptr(), host.len() as _, std::ptr::null_mut(), 0, libc::NI_NAMEREQD)
    };
    // SAFETY: as above.
    (error == 0).then(|| unsafe { CStr::from_ptr(host.as_ptr()) }.to_string_lossy().into_owned())
}

/// Why a host can't be asked: the text of the JDK is only there with a ConnectException.
pub(crate) enum PingError { Socket(Error), Connect(Error) }

type Ping<T> = Result<T, PingError>;

const ECHO_PORT: u16 = 7;

/// isReachable0
pub(crate) fn is_reachable(to: SocketAddress, from: Option<SocketAddress>, timeout: i32, ttl: i32) -> Ping<bool> {
    let family = to.bytes.sin6_family as i32;
    // Most often only root may have such a socket.
    let protocol = if to.is_v6() { libc::IPPROTO_ICMPV6 } else { libc::IPPROTO_ICMP };
    // SAFETY: a new descriptor.
    let raw = unsafe { libc::socket(family, libc::SOCK_RAW, protocol) };
    if raw == -1 {
        let socket = socket(family, libc::SOCK_STREAM).map_err(PingError::Socket)?;
        prepare(&socket, from, ttl)?;
        return tcp_ping(&socket, to, timeout);
    }
    // SAFETY: nobody else has it.
    let socket = unsafe { OwnedFd::from_raw_fd(raw) };
    #[cfg(target_os = "linux")]
    if to.is_v6() {
        // The kernel makes the checksum only if asked.
        let _ = set_option(&socket, libc::SOL_RAW, libc::IPV6_CHECKSUM, 2);
    }
    set_option(&socket, libc::SOL_SOCKET, libc::SO_RCVBUF, 60 * 1024)?;
    prepare(&socket, from, ttl)?;
    icmp_ping(&socket, to, timeout)
}

fn set_option(socket: &OwnedFd, level: i32, option: i32, value: i32) -> Ping<()> {
    // SAFETY: the system reads an int.
    let result = unsafe { libc::setsockopt(socket.as_raw_fd(), level, option, (&raw const value).cast(), size_of::<i32>() as libc::socklen_t) };
    if result < 0 { Err(PingError::Socket(Error::last_os_error())) } else { Ok(()) }
}

/// The most hops, and the interface; and it doesn't block.
fn prepare(socket: &OwnedFd, from: Option<SocketAddress>, ttl: i32) -> Ping<()> {
    let fd = socket.as_raw_fd();
    let mut own = SocketAddress::empty();
    // SAFETY: the socket is open, and the addresses have their length.
    unsafe {
        if ttl > 0 {
            let is_v6 = libc::getsockname(fd, (&raw mut own.bytes).cast(), &raw mut own.len) == 0 && own.is_v6();
            let (level, option) = if is_v6 { (libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS) } else { (libc::IPPROTO_IP, libc::IP_TTL) };
            set_option(socket, level, option, ttl)?;
        }
        if let Some(from) = from {
            if libc::bind(fd, from.as_ptr(), from.len) < 0 { return Err(PingError::Socket(Error::last_os_error())); }
        }
        libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK);
    }
    Ok(())
}

/// NET_Wait: the milliseconds that are left when the socket is ready, or None.
fn wait(socket: &OwnedFd, events: i16, timeout: i32) -> Option<i32> {
    let end = Instant::now() + Duration::from_millis(timeout.max(0) as u64);
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        let mut poll = libc::pollfd { fd: socket.as_raw_fd(), events, revents: 0 };
        // SAFETY: one pollfd.
        let is_ready = unsafe { libc::poll(&mut poll, 1, left) } > 0;
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        if is_ready { return Some(left); }
        if left < 1 { return None; }
    }
}

/// tcp_ping4 and tcp_ping6: a host that refuses is there too.
fn tcp_ping(socket: &OwnedFd, mut to: SocketAddress, timeout: i32) -> Ping<bool> {
    // It is at the same place in both.
    to.bytes.sin6_port = ECHO_PORT.to_be();
    // SAFETY: the address has its length.
    if unsafe { libc::connect(socket.as_raw_fd(), to.as_ptr(), to.len) } == 0 { return Ok(true); }
    let error = Error::last_os_error();
    match error.raw_os_error().unwrap_or(0) {
        libc::ECONNREFUSED => return Ok(true),
        libc::ENETUNREACH | libc::EAFNOSUPPORT | libc::EADDRNOTAVAIL => return Ok(false),
        // For a socket that is bound to the loopback interface.
        libc::EINVAL | libc::EHOSTUNREACH if cfg!(target_os = "linux") => return Ok(false),
        libc::EINPROGRESS => {}
        _ => return Err(PingError::Connect(error)),
    }
    if wait(socket, libc::POLLOUT, timeout).is_none() { return Ok(false); }
    let (mut result, mut len) = (0i32, size_of::<i32>() as libc::socklen_t);
    // SAFETY: the system writes an int.
    let status = unsafe { libc::getsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut result).cast(), &mut len) };
    if status < 0 { result = Error::last_os_error().raw_os_error().unwrap_or(0); }
    Ok(matches!(result, 0 | libc::ECONNREFUSED))
}

/// ping4 and ping6: a request each second, until an answer comes or the time is over.
fn icmp_ping(socket: &OwnedFd, to: SocketAddress, mut timeout: i32) -> Ping<bool> {
    const REQUEST_LEN: usize = 24;
    let is_v6 = to.is_v6();
    let (request_type, reply_type) = if is_v6 { (128, 129) } else { (8, 0) };
    let id = (std::process::id() as u16).to_be_bytes();
    let mut sequence = 1u16;
    loop {
        let mut request = [0u8; REQUEST_LEN];
        request[0] = request_type;
        request[4..6].copy_from_slice(&id);
        request[6..8].copy_from_slice(&sequence.to_be_bytes());
        sequence = sequence.wrapping_add(1);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        request[8..16].copy_from_slice(&now.as_secs().to_ne_bytes());
        request[16..].copy_from_slice(&(now.subsec_micros() as u64).to_ne_bytes());
        if !is_v6 { let sum = checksum(&request); request[2..4].copy_from_slice(&sum.to_be_bytes()); }

        // SAFETY: the request and the address have their length.
        if unsafe { libc::sendto(socket.as_raw_fd(), request.as_ptr().cast(), request.len(), 0, to.as_ptr(), to.len) } < 0 {
            let error = Error::last_os_error();
            match error.raw_os_error().unwrap_or(0) {
                libc::EINPROGRESS => {}
                libc::EINVAL | libc::EHOSTUNREACH if cfg!(target_os = "linux") => return Ok(false),
                _ => return Err(PingError::Socket(error)),
            }
        }

        let mut left = timeout.min(1000);
        while let Some(rest) = wait(socket, libc::POLLIN, left) {
            let mut answer = [0u8; 1500];
            let (n, from) = SocketAddress::from_call(|address, len| unsafe {
                libc::recvfrom(socket.as_raw_fd(), answer.as_mut_ptr().cast(), answer.len(), 0, address, len) as i32
            });
            let answer = &answer[..n.max(0) as usize];
            // With IPv4 its header comes first.
            let header = if is_v6 { 0 } else { answer.first().map_or(0, |b| (b & 15) as usize * 4) };
            let least = if is_v6 { 8 } else { REQUEST_LEN };
            if let Some(reply) = answer.get(header..).filter(|reply| reply.len() >= least) {
                let is_from_it = if is_v6 {
                    let wanted = to.bytes.sin6_addr.s6_addr;
                    wanted == from.bytes.sin6_addr.s6_addr || wanted == [0; 16]
                } else {
                    to.v4_address() == from.v4_address() || to.v4_address() == [0; 4]
                };
                if reply[0] == reply_type && reply[4..6] == id && is_from_it { return Ok(true); }
            }
            left = rest;
            if left <= 0 { break; }
        }
        timeout = timeout.saturating_sub(1000);
        if timeout <= 0 { return Ok(false); }
    }
}

/// in_cksum
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c.get(1).copied().unwrap_or(0)]) as u32).sum();
    while sum >> 16 != 0 { sum = (sum & 0xffff) + (sum >> 16); }
    !(sum as u16)
}
