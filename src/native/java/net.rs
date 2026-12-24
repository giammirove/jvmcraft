//! java.net.NetworkInterface and what InetAddress asks the system (libnet's NetworkInterface.c
//! and net_util.c), on top of `os_net`.

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::os_net::{self, Address, Interface, NetError};
use crate::runtime::jvm::{vm, vm_mut, GcRoot, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::ju4;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const NETWORK_INTERFACE: &str = "java/net/NetworkInterface";
const INTERFACE_ADDRESS: &str = "java/net/InterfaceAddress";
/// InetAddress.IPv6
const IPV6: i32 = 2;

impl JavaThread {
    pub(crate) fn lookup_network(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            // These only look up fields.
            (NETWORK_INTERFACE | "java/net/InetAddress" | "java/net/Inet4Address" | "java/net/Inet6Address", "init") => |_, _, _, _, _| Ok(Slot::NONE),
            ("java/net/InetAddress", "isIPv4Available") => |jt, _, _, _, _| Ok(Slot::int(jt.blocking_native(false, os_net::is_ipv4_supported) as i32)),
            ("java/net/InetAddress", "isIPv6Supported") => |jt, _, _, _, _| Ok(Slot::int(jt.is_ipv6_available()? as i32)),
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

    /// ipv6_available: asked once, when the JDK would load libnet.
    fn is_ipv6_available(&mut self) -> Result<bool> {
        static IS_AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if let Some(&known) = IS_AVAILABLE.get() { return Ok(known); }
        let property = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "java.net.preferIPv4Stack")?;
        let prefers_ipv4 = self.call_and_resolve_method("java/lang/Boolean", "getBoolean", "(Ljava/lang/String;)Z", &[Slot::obj_ref(property)])?.as_int() != 0;
        self.check_pending()?;
        let is_supported = self.blocking_native(false, os_net::is_ipv6_supported);
        Ok(*IS_AVAILABLE.get_or_init(|| is_supported && !prefers_ipv4))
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

    /// What an InetAddress has (getInetAddress_addr, getInet6Address_ipaddress and _scopeid).
    fn inet_address(&mut self, object: ju4) -> Result<Address> {
        let object = self.non_null_ref(object)?;
        let heap = vm!(self, heap);
        let object = heap.get_obj_view(object)?;
        let holder = heap.get_obj_view(object.get_field("holder")?.as_ref())?;
        if holder.get_field("family")?.as_int() != IPV6 {
            return Ok(Address::V4 { address: holder.get_field("address")?.as_int().to_be_bytes(), broadcast: None });
        }
        let holder = heap.get_obj_view(object.get_field("holder6")?.as_ref())?;
        let bytes = heap.get_array_view(holder.get_field("ipaddress")?.as_ref())?;
        let address = std::array::from_fn(|i| bytes.bytes()[i]);
        Ok(Address::V6 { address, scope: holder.get_field("scope_id")?.as_int() as u32 })
    }

    fn check_pending(&mut self) -> Result<()> {
        match self.pending_exception.take() {
            Some(e) => Err(crate::runtime::errors::PendingException(e).into()),
            None => Ok(()),
        }
    }

    /// An object from the constructor without parameters.
    fn construct(&mut self, class: &str) -> Result<GcRoot> {
        let object = self.new_instance(class)?;
        let object = self.gc_root(object);
        self.call_and_resolve_method(class, "<init>", "()V", &[Slot::obj_ref(object.get())])?;
        self.check_pending()?;
        Ok(object)
    }

    fn new_array(&mut self, class: &str, len: usize) -> Result<GcRoot> {
        let array = vm!(self, heap).alloc_array(class, vec![Slot::NULL; len], len)?;
        Ok(self.gc_root(array))
    }

    fn set_element(&mut self, array: &GcRoot, i: usize, value: &GcRoot) -> Result<()> {
        vm!(self, heap).get_array_view(array.get())?.set(i, Slot::obj_ref(value.get()))
    }

    fn new_byte_array(&mut self, bytes: &[u8]) -> Result<ju4> {
        vm!(self, heap).alloc_array("B", bytes.iter().map(|&b| Slot::int(b as i8 as i32)).collect(), bytes.len())
    }

    fn set_field(&mut self, object: &GcRoot, field: &str, value: Slot) -> Result<()> { vm!(self, heap).get_obj_view(object.get())?.put_field(field, value) }
    fn set_reference(&mut self, object: &GcRoot, field: &str, value: &GcRoot) -> Result<()> { self.set_field(object, field, Slot::obj_ref(value.get())) }
    /// An object that another one has in this field.
    fn part(&mut self, object: &GcRoot, field: &str) -> Result<GcRoot> {
        let part = vm!(self, heap).get_obj_view(object.get())?.get_field(field)?.as_ref();
        Ok(self.gc_root(part))
    }

    fn new_inet4_address(&mut self, address: [u8; 4]) -> Result<GcRoot> {
        let object = self.construct("java/net/Inet4Address")?;
        let holder = self.part(&object, "holder")?;
        self.set_field(&holder, "address", Slot::int(i32::from_be_bytes(address)))?;
        Ok(object)
    }

    /// `interface`: the NetworkInterface that a scope is of.
    pub(crate) fn new_inet6_address(&mut self, address: [u8; 16], scope: u32, interface: Option<&GcRoot>) -> Result<GcRoot> {
        let object = self.construct("java/net/Inet6Address")?;
        let holder = self.part(&object, "holder6")?;
        let bytes = self.new_byte_array(&address)?;
        self.set_field(&holder, "ipaddress", Slot::obj_ref(bytes))?;
        if scope != 0 {
            // setInet6Address_scopeid
            self.set_field(&holder, "scope_id", Slot::int(scope as i32))?;
            self.set_field(&holder, "scope_id_set", Slot::int((scope as i32 > 0) as i32))?;
            if let Some(interface) = interface { self.set_reference(&holder, "scope_ifname", interface)?; }
        }
        Ok(object)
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
