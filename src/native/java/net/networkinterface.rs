//! java.net.NetworkInterface: libnet's NetworkInterface.c, on top of `os_net`.

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::os_net::{self, Address, Interface, NetError};
use crate::runtime::jvm::{vm, vm_mut, GcRoot, JavaThread};
use crate::runtime::types::Slot;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const NETWORK_INTERFACE: &str = "java/net/NetworkInterface";
const INTERFACE_ADDRESS: &str = "java/net/InterfaceAddress";

impl JavaThread {
    pub(crate) fn lookup_network(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            // It only looks up fields.
            (NETWORK_INTERFACE, "init") => |_, _, _, _, _| Ok(Slot::NONE),
            (NETWORK_INTERFACE, "getAll") => |jt, _, _, _, _| {
                let all = jt.network_interfaces()?;
                // enumInterfaces has null for an empty list.
                if all.is_empty() { return Ok(Slot::NULL); }
                let array = jt.new_array(NETWORK_INTERFACE, all.len())?;
                for (i, interface) in all.iter().enumerate() {
                    let object = jt.new_network_interface(interface)?;
                    jt.set_element(&array, i, &object)?;
                }
                Ok(Slot::obj_ref(array.get()))
            },
            (NETWORK_INTERFACE, "getByName0") => |jt, args, _, _, _| {
                let name = jt.interface_name(args.params[0])?;
                let parent = name.split(':').next().unwrap_or(&name);
                let mut found = jt.network_interfaces()?.into_iter().find(|i| i.name == parent);
                if parent != name { found = found.and_then(|i| i.children.into_iter().find(|c| c.name == name)); }
                jt.network_interface_or_null(found)
            },
            (NETWORK_INTERFACE, "getByIndex0") => |jt, args, _, _, _| {
                let index = args.params[0].as_int();
                if index <= 0 { return Ok(Slot::NULL); }
                let found = jt.network_interfaces()?.into_iter().find(|i| i.index == index);
                jt.network_interface_or_null(found)
            },
            (NETWORK_INTERFACE, "getByInetAddress0") => |jt, args, _, _, _| {
                let wanted = jt.inet_address(args.params[0].as_ref())?;
                let found = os_net::bound_interface(jt.network_interfaces()?, &wanted);
                jt.network_interface_or_null(found)
            },
            (NETWORK_INTERFACE, "boundInetAddress0") => |jt, args, _, _, _| {
                let wanted = jt.inet_address(args.params[0].as_ref())?;
                let is_ipv4 = matches!(wanted, Address::V4 { .. });
                let is_ipv6 = !is_ipv4 && jt.is_ipv6_available()?;
                let all = jt.in_network(move || os_net::interfaces(is_ipv4, is_ipv6))?;
                Ok(Slot::int(os_net::bound_interface(all, &wanted).is_some() as i32))
            },
            (NETWORK_INTERFACE, "isUp0") => |jt, args, _, _, _| jt.interface_flags(args, libc::IFF_UP | libc::IFF_RUNNING),
            (NETWORK_INTERFACE, "isLoopback0") => |jt, args, _, _, _| jt.interface_flags(args, libc::IFF_LOOPBACK),
            (NETWORK_INTERFACE, "isP2P0") => |jt, args, _, _, _| jt.interface_flags(args, libc::IFF_POINTOPOINT),
            (NETWORK_INTERFACE, "supportsMulticast0") => |jt, args, _, _, _| jt.interface_flags(args, libc::IFF_MULTICAST),
            (NETWORK_INTERFACE, "getMTU0") => |jt, args, _, _, _| {
                let name = jt.interface_name(args.params[0])?;
                Ok(Slot::int(jt.in_network(|| os_net::mtu(&name))?))
            },
            (NETWORK_INTERFACE, "getMacAddr0") => |jt, args, _, _, _| {
                let name = jt.interface_name(args.params[1])?;
                let Some(address) = jt.in_network(|| os_net::mac_address(&name))? else { return Ok(Slot::NULL) };
                Ok(Slot::obj_ref(jt.new_byte_array(&address)?))
            },
            _ => return None,
        })
    }

    /// Run it in native code; a failure is a SocketException (JNU_ThrowByNameWithMessageAndLastError).
    fn in_network<T>(&mut self, f: impl FnOnce() -> std::result::Result<T, NetError>) -> Result<T> {
        self.blocking_native(false, f).map_err(|(what, e)| {
            let error = crate::utils::error_string(e.raw_os_error().unwrap_or(0));
            self.alloc_exception_msg("java/net/SocketException", &format!("{error} ({what})")).into()
        })
    }

    fn network_interfaces(&mut self) -> Result<Vec<Interface>> {
        let ipv6 = self.is_ipv6_available()?;
        self.in_network(move || os_net::interfaces(true, ipv6))
    }

    fn interface_name(&mut self, name: Slot) -> Result<String> {
        if name.as_ref() == 0 { return Err(self.alloc_exception_msg("java/lang/NullPointerException", "network interface name is NULL").into()); }
        vm!(self, heap).get_string(name.as_ref())
    }

    /// Whether it has all of these flags.
    fn interface_flags(&mut self, args: &NativeArgs, wanted: i32) -> Result<Slot> {
        let name = self.interface_name(args.params[0])?;
        Ok(Slot::int((self.in_network(|| os_net::flags(&name))? & wanted == wanted) as i32))
    }

    fn network_interface_or_null(&mut self, interface: Option<Interface>) -> Result<Slot> {
        Ok(match interface { Some(i) => Slot::obj_ref(self.new_network_interface(&i)?.get()), None => Slot::NULL })
    }

    /// createNetworkInterface
    fn new_network_interface(&mut self, interface: &Interface) -> Result<GcRoot> {
        let object = self.construct(NETWORK_INTERFACE)?;
        let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &interface.name)?;
        self.set_field(&object, "name", Slot::obj_ref(name))?;
        self.set_field(&object, "displayName", Slot::obj_ref(name))?;
        self.set_field(&object, "index", Slot::int(interface.index))?;
        self.set_field(&object, "virtual", Slot::int(interface.is_virtual as i32))?;

        let count = interface.addresses.len();
        let (addresses, bindings) = (self.new_array("java/net/InetAddress", count)?, self.new_array(INTERFACE_ADDRESS, count)?);
        for (i, a) in interface.addresses.iter().enumerate() {
            let (address, broadcast) = match a.address {
                Address::V4 { address, broadcast } => {
                    let address = self.new_inet4_address(address)?;
                    (address, broadcast.map(|b| self.new_inet4_address(b)).transpose()?)
                }
                Address::V6 { address, scope } => (self.new_inet6_address(address, scope, Some(&object))?, None),
            };
            let binding = self.construct(INTERFACE_ADDRESS)?;
            self.set_reference(&binding, "address", &address)?;
            if let Some(broadcast) = &broadcast { self.set_reference(&binding, "broadcast", broadcast)?; }
            self.set_field(&binding, "maskLength", Slot::int(a.prefix as i32))?;
            self.set_element(&bindings, i, &binding)?;
            self.set_element(&addresses, i, &address)?;
        }
        let children = self.new_array(NETWORK_INTERFACE, interface.children.len())?;
        for (i, child) in interface.children.iter().enumerate() {
            let child = self.new_network_interface(child)?;
            self.set_reference(&child, "parent", &object)?;
            self.set_element(&children, i, &child)?;
        }
        self.set_reference(&object, "addrs", &addresses)?;
        self.set_reference(&object, "bindings", &bindings)?;
        self.set_reference(&object, "childs", &children)?;
        Ok(object)
    }
}
