//! java.net.Inet4AddressImpl and Inet6AddressImpl: names and addresses of hosts (libnet's
//! Inet4AddressImpl.c and Inet6AddressImpl.c), on top of `os_net`.

use std::ffi::CString;

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::os_net::{self, Address, PingError, SocketAddress};
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{error_string, ju4};

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const IMPL4: &str = "java/net/Inet4AddressImpl";
const IMPL6: &str = "java/net/Inet6AddressImpl";
const UNKNOWN_HOST: &str = "java/net/UnknownHostException";

/// InetAddressResolver.LookupPolicy
const IPV4: i32 = 1;
const IPV6: i32 = 2;
const IPV4_FIRST: i32 = 4;
const IPV6_FIRST: i32 = 8;

impl JavaThread {
    pub(crate) fn lookup_host_names(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            // These only look up fields.
            ("java/net/InetAddress" | "java/net/Inet4Address" | "java/net/Inet6Address", "init") => |_, _, _, _, _| Ok(Slot::NONE),
            ("java/net/InetAddress", "isIPv4Available") => |jt, _, _, _, _| Ok(Slot::int(jt.blocking_native(false, os_net::is_ipv4_supported) as i32)),
            ("java/net/InetAddress", "isIPv6Supported") => |jt, _, _, _, _| Ok(Slot::int(jt.is_ipv6_available()? as i32)),
            (IMPL4 | IMPL6, "getLocalHostName") => |jt, _, _, _, _| {
                let name = jt.blocking_native(false, os_net::local_host_name);
                jt.new_host_name(&name)
            },
            (IMPL4, "lookupAllHostAddr") => |jt, args, _, _, _| jt.addresses_of_host(args, true),
            (IMPL6, "lookupAllHostAddr") => |jt, args, _, _, _| jt.addresses_of_host(args, false),
            (IMPL4 | IMPL6, "getHostByAddr") => |jt, args, _, _, _| {
                let address = jt.address_in(args.params[0].as_ref(), 0)?;
                match jt.blocking_native(true, || os_net::host_name_of(&address)) {
                    Some(name) => jt.new_host_name(&name),
                    None => Err(jt.alloc_exception(UNKNOWN_HOST).into()),
                }
            },
            (IMPL4, "isReachable0") => |jt, args, _, _, _| {
                let int = |i: usize| args.params[i].as_int();
                jt.is_host_reachable((args.params[0].as_ref(), 0), (args.params[2].as_ref(), 0), int(1), int(3))
            },
            (IMPL6, "isReachable0") => |jt, args, _, _, _| {
                if !jt.is_ipv6_available()? { return Ok(Slot::int(0)); }
                let int = |i: usize| args.params[i].as_int();
                jt.is_host_reachable((args.params[0].as_ref(), int(1)), (args.params[3].as_ref(), int(5)), int(2), int(4))
            },
            _ => return None,
        })
    }

    fn new_host_name(&mut self, name: &str) -> Result<Slot> {
        Ok(Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?))
    }

    /// The address that a byte[] has.
    fn address_in(&mut self, array: ju4, scope: i32) -> Result<SocketAddress> {
        let array = vm!(self, heap).get_array_view(array)?;
        let bytes = array.bytes();
        Ok(match bytes.try_into() {
            Ok(v4) => SocketAddress::v4(v4, 0),
            Err(_) => SocketAddress::v6(std::array::from_fn(|i| bytes[i]), scope.max(0) as u32, 0),
        })
    }

    /// Each address is a byte[] and its scope; the second may be null.
    fn is_host_reachable(&mut self, to: (ju4, i32), from: (ju4, i32), timeout: i32, ttl: i32) -> Result<Slot> {
        let to = self.address_in(to.0, to.1)?;
        let from = if from.0 == 0 { None } else { Some(self.address_in(from.0, from.1)?) };
        match self.blocking_native(true, || os_net::is_reachable(to, from, timeout, ttl)) {
            Ok(is_reachable) => Ok(Slot::int(is_reachable as i32)),
            Err(PingError::Socket(e)) => Err(self.alloc_exception_msg("java/net/SocketException", &error_string(e.raw_os_error().unwrap_or(0))).into()),
            Err(PingError::Connect(e)) => {
                let message = format!("{} (connect failed)", error_string(e.raw_os_error().unwrap_or(0)));
                Err(self.alloc_exception_msg("java/net/ConnectException", &message).into())
            }
        }
    }

    /// lookupAllHostAddr
    fn addresses_of_host(&mut self, args: &NativeArgs, only_ipv4: bool) -> Result<Slot> {
        let host = args.params[0].as_ref();
        if host == 0 { return Err(self.alloc_exception_msg("java/lang/NullPointerException", "host argument is null").into()); }
        let host = self.gc_root(host);
        let policy = if only_ipv4 { IPV4 } else { args.params[1].as_int() };
        let family = match policy & (IPV4 | IPV6) { IPV4 => libc::AF_INET, IPV6 => libc::AF_INET6, _ => libc::AF_UNSPEC };

        let text = vm!(self, heap).get_string(host.get())?;
        let Ok(name) = CString::new(text.as_str()) else {
            return Err(self.alloc_exception_msg("java/lang/IllegalArgumentException", "NUL character not allowed in platform string").into());
        };
        let mut addresses = match self.blocking_native(true, || os_net::addresses_of(&name, family)) {
            Ok(addresses) => addresses,
            Err(error) => return Err(self.alloc_exception_msg(UNKNOWN_HOST, &format!("{text}: {error}")).into()),
        };
        // The order in each family stays.
        if policy & IPV6_FIRST != 0 {
            addresses.sort_by_key(|a| matches!(a, Address::V4 { .. }));
        } else if policy & IPV4_FIRST != 0 {
            addresses.sort_by_key(|a| matches!(a, Address::V6 { .. }));
        }

        let array = self.new_array("java/net/InetAddress", addresses.len())?;
        for (i, address) in addresses.into_iter().enumerate() {
            let address = match address {
                Address::V4 { address, .. } => self.new_inet4_address(address)?,
                Address::V6 { address, scope } => self.new_inet6_address(address, scope, None)?,
            };
            // setInetAddress_hostName
            let holder = self.part(&address, "holder")?;
            self.set_reference(&holder, "hostName", &host)?;
            self.set_reference(&holder, "originalHostName", &host)?;
            self.set_element(&array, i, &address)?;
        }
        Ok(Slot::obj_ref(array.get()))
    }
}
