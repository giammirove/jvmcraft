//! Network interfaces of Linux, for java.net.NetworkInterface: libnet's NetworkInterface.c and
//! net_util_md.c without the Java part. All of it runs in native code
//! (`JavaThread::blocking_native`).

use std::ffi::CStr;
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// What went wrong, and the text that the JDK gives with it.
pub(crate) type NetError = (&'static str, Error);
type Result<T> = std::result::Result<T, NetError>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Address {
    V4 { address: [u8; 4], broadcast: Option<[u8; 4]> },
    V6 { address: [u8; 16], scope: u32 },
}

#[derive(Clone, Debug)]
pub(crate) struct InterfaceAddress { pub(crate) address: Address, pub(crate) prefix: i16 }

/// netif
#[derive(Debug)]
pub(crate) struct Interface {
    pub(crate) name: String,
    pub(crate) index: i32,
    pub(crate) is_virtual: bool,
    pub(crate) addresses: Vec<InterfaceAddress>,
    pub(crate) children: Vec<Interface>,
}

fn socket(family: i32, kind: i32) -> std::io::Result<OwnedFd> {
    // SAFETY: a new descriptor, which nobody else has.
    unsafe {
        let fd = libc::socket(family, kind, 0);
        if fd < 0 { Err(Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd)) }
    }
}

fn is_unsupported(e: &Error) -> bool { matches!(e.raw_os_error(), Some(libc::EPROTONOSUPPORT | libc::EAFNOSUPPORT)) }

/// openSocket. None: the system doesn't have this family.
fn open_socket(family: i32) -> Result<Option<OwnedFd>> {
    match socket(family, libc::SOCK_DGRAM) {
        Ok(s) => Ok(Some(s)),
        Err(e) if is_unsupported(&e) => Ok(None),
        Err(e) => Err(("Socket creation failed", e)),
    }
}

/// openSocketWithFallback
fn any_socket() -> Result<OwnedFd> {
    match socket(libc::AF_INET, libc::SOCK_DGRAM) {
        Err(e) if is_unsupported(&e) => socket(libc::AF_INET6, libc::SOCK_DGRAM).map_err(|e| ("IPV6 Socket creation failed", e)),
        s => s.map_err(|e| ("IPV4 Socket creation failed", e)),
    }
}

/// IPv4_supported
pub(crate) fn is_ipv4_supported() -> bool { socket(libc::AF_INET, libc::SOCK_STREAM).is_ok() }

/// IPv6_supported: there are such sockets, and an interface has such an address.
pub(crate) fn is_ipv6_supported() -> bool {
    socket(libc::AF_INET6, libc::SOCK_STREAM).is_ok() && std::fs::read("/proc/net/if_inet6").is_ok_and(|text| !text.is_empty())
}

/// An ifreq with the start of the name, as far as it fits.
fn request(name: &str) -> libc::ifreq {
    // SAFETY: plain numbers.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    let len = request.ifr_name.len() - 1;
    for (to, from) in request.ifr_name[..len].iter_mut().zip(name.bytes()) { *to = from as libc::c_char; }
    request
}

fn ioctl(socket: &OwnedFd, what: libc::Ioctl, request: &mut libc::ifreq) -> std::io::Result<()> {
    // SAFETY: a request that takes an ifreq.
    if unsafe { libc::ioctl(socket.as_raw_fd(), what, request) } < 0 { Err(Error::last_os_error()) } else { Ok(()) }
}

/// getIndex
fn index(socket: &OwnedFd, name: &str) -> i32 {
    let mut request = request(name);
    // SAFETY: the field that this request fills in.
    ioctl(socket, libc::SIOCGIFINDEX, &mut request).map_or(-1, |()| unsafe { request.ifr_ifru.ifru_ifindex })
}

fn socket_flags(socket: &OwnedFd, name: &str) -> std::io::Result<i32> {
    let mut request = request(name);
    ioctl(socket, libc::SIOCGIFFLAGS, &mut request)?;
    // SAFETY: the field that this request fills in.
    Ok(unsafe { request.ifr_ifru.ifru_flags } as u16 as i32)
}

/// getFlags0: IFF_*
pub(crate) fn flags(name: &str) -> Result<i32> { socket_flags(&any_socket()?, name).map_err(|e| ("getFlags() failed", e)) }

/// getMTU
pub(crate) fn mtu(name: &str) -> Result<i32> {
    let mut request = request(name);
    ioctl(&any_socket()?, libc::SIOCGIFMTU, &mut request).map_err(|e| ("ioctl(SIOCGIFMTU) failed", e))?;
    // SAFETY: the field that this request fills in.
    Ok(unsafe { request.ifr_ifru.ifru_mtu })
}

/// getMacAddress, unless that is all zeros.
pub(crate) fn mac_address(name: &str) -> Result<Option<[u8; 6]>> {
    let mut request = request(name);
    ioctl(&any_socket()?, libc::SIOCGIFHWADDR, &mut request).map_err(|e| ("ioctl(SIOCGIFHWADDR) failed", e))?;
    // SAFETY: the field that this request fills in.
    let data = unsafe { request.ifr_ifru.ifru_hwaddr.sa_data };
    let address = std::array::from_fn(|i| data[i] as u8);
    Ok((address != [0; 6]).then_some(address))
}

/// addif: the last found interface and the last found address come first.
fn add(socket: &OwnedFd, all: &mut Vec<Interface>, name: &str, address: InterfaceAddress) {
    let new = |name: &str, is_virtual| Interface { name: name.to_string(), index: index(socket, name), is_virtual, addresses: vec![], children: vec![] };
    let find = |all: &mut Vec<Interface>, name: &str, is_virtual| {
        let at = all.iter().position(|i| i.name == name);
        at.unwrap_or_else(|| { all.insert(0, new(name, is_virtual)); 0 })
    };
    // One like eth0:1 is virtual, and below eth0 if there is that.
    let parent = name.split_once(':').map(|(parent, _)| parent);
    let known_parent = parent.filter(|p| socket_flags(socket, p).is_ok());
    let at = find(all, known_parent.unwrap_or(name), parent.is_some() && known_parent.is_none());
    let interface = &mut all[at];
    interface.addresses.insert(0, address.clone());
    if known_parent.is_some() {
        let at = find(&mut interface.children, name, true);
        interface.children[at].addresses.insert(0, address);
    }
}

fn ipv4_of(address: &libc::sockaddr) -> [u8; 4] { std::array::from_fn(|i| address.sa_data[2 + i] as u8) }

/// enumIPv4Interfaces
fn add_ipv4(socket: &OwnedFd, all: &mut Vec<Interface>) -> Result<()> {
    let failed = |_| ("ioctl(SIOCGIFCONF) failed", Error::last_os_error());
    let configuration = |buffer: &mut Vec<libc::ifreq>| {
        let mut c = libc::ifconf {
            ifc_len: std::mem::size_of_val(buffer.as_slice()) as i32,
            ifc_ifcu: libc::__c_anonymous_ifc_ifcu { ifcu_req: if buffer.is_empty() { std::ptr::null_mut() } else { buffer.as_mut_ptr() } },
        };
        // SAFETY: as many bytes as it says. Without a buffer it tells how many there are.
        let result = unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCGIFCONF, &mut c) };
        if result < 0 { Err(()) } else { Ok(c.ifc_len as usize / size_of::<libc::ifreq>()) }
    };
    let mut found = vec![];
    let count = configuration(&mut found).map_err(failed)?;
    found.resize(count, request(""));
    if count > 0 { let filled = configuration(&mut found).map_err(failed)?; found.truncate(filled); }
    for entry in found {
        // SAFETY: SIOCGIFCONF fills in the name, which ends with 0, and the address.
        let (name, address) = unsafe { (CStr::from_ptr(entry.ifr_name.as_ptr()).to_string_lossy().into_owned(), entry.ifr_ifru.ifru_addr) };
        if address.sa_family != libc::AF_INET as u16 { continue; }
        let ask = |what| {
            let mut request = entry;
            // SAFETY: both requests fill in an address.
            ioctl(socket, what, &mut request).ok().map(|()| ipv4_of(unsafe { &request.ifr_ifru.ifru_addr }))
        };
        let has_broadcast = socket_flags(socket, &name).is_ok_and(|f| f & libc::IFF_BROADCAST != 0);
        let broadcast = if has_broadcast { ask(libc::SIOCGIFBRDADDR) } else { None };
        // translateIPv4AddressToPrefix
        let prefix = ask(libc::SIOCGIFNETMASK).map_or(0, |mask| 32 - u32::from_be_bytes(mask).trailing_zeros() as i16);
        add(socket, all, &name, InterfaceAddress { address: Address::V4 { address: ipv4_of(&address), broadcast }, prefix });
    }
    Ok(())
}

/// enumIPv6Interfaces. A line has the address, and the index, prefix length, scope, state and
/// name of the interface.
fn add_ipv6(socket: &OwnedFd, all: &mut Vec<Interface>) {
    let Ok(text) = std::fs::read_to_string("/proc/net/if_inet6") else { return };
    for line in text.lines() {
        let fields = Vec::from_iter(line.split_whitespace());
        let &[address, index, prefix, _, _, name] = fields.as_slice() else { continue };
        let number = |s| u32::from_str_radix(s, 16).ok();
        let (Ok(address), Some(scope), Some(prefix)) = (u128::from_str_radix(address, 16), number(index), number(prefix)) else { continue };
        add(socket, all, name, InterfaceAddress { address: Address::V6 { address: address.to_be_bytes(), scope }, prefix: prefix as i16 });
    }
}

/// enumInterfaces, of these families.
pub(crate) fn interfaces(ipv4: bool, ipv6: bool) -> Result<Vec<Interface>> {
    let mut all = vec![];
    if ipv4 { if let Some(socket) = open_socket(libc::AF_INET)? { add_ipv4(&socket, &mut all)?; } }
    if ipv6 { if let Some(socket) = open_socket(libc::AF_INET6)? { add_ipv6(&socket, &mut all); } }
    Ok(all)
}

/// find_bound_interface. A scope of 0 is any.
pub(crate) fn bound_interface(all: Vec<Interface>, wanted: &Address) -> Option<Interface> {
    all.into_iter().find(|interface| {
        for a in &interface.addresses {
            match (&a.address, wanted) {
                (Address::V4 { address, .. }, Address::V4 { address: wanted, .. }) if address == wanted => return true,
                // All of an interface have the same scope.
                (Address::V6 { scope, .. }, Address::V6 { scope: wanted, .. }) if *wanted != 0 && scope != wanted => return false,
                (Address::V6 { address, .. }, Address::V6 { address: wanted, .. }) if address == wanted => return true,
                _ => {}
            }
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_below_its_interface() {
        let socket = open_socket(libc::AF_INET).unwrap().unwrap();
        let address = |last| InterfaceAddress { address: Address::V4 { address: [127, 0, 0, last], broadcast: None }, prefix: 8 };
        let mut all = vec![];
        add(&socket, &mut all, "lo", address(1));
        add(&socket, &mut all, "lo:1", address(2));
        add(&socket, &mut all, "none:1", address(3));
        let names = Vec::from_iter(all.iter().map(|i| (i.name.as_str(), i.is_virtual, i.addresses.len(), i.children.len())));
        assert_eq!(names, [("none:1", true, 1, 0), ("lo", false, 2, 1)]);
        assert_eq!((all[1].children[0].name.as_str(), all[1].children[0].is_virtual), ("lo:1", true));
        assert_eq!(bound_interface(all, &address(2).address).unwrap().name, "lo");
    }
}
