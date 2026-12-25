//! java.net, on top of `os_net`. Here is what libnet has in net_util.c.

mod inetaddressimpl;
#[cfg(any(target_os = "linux", target_os = "emscripten"))]
mod networkinterface;

use color_eyre::eyre::Result;

use crate::os_net::{self, Address};
use crate::runtime::jvm::{vm, vm_mut, GcRoot, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::ju4;

/// InetAddress.IPv6
const IPV6: i32 = 2;

impl JavaThread {
    /// ipv6_available: asked once, when the JDK would load libnet.
    pub(crate) fn is_ipv6_available(&mut self) -> Result<bool> {
        static IS_AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if let Some(&known) = IS_AVAILABLE.get() { return Ok(known); }
        let property = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "java.net.preferIPv4Stack")?;
        let prefers_ipv4 = self.call_and_resolve_method("java/lang/Boolean", "getBoolean", "(Ljava/lang/String;)Z", &[Slot::obj_ref(property)])?.as_int() != 0;
        self.check_pending()?;
        let is_supported = self.blocking_native(false, os_net::is_ipv6_supported);
        Ok(*IS_AVAILABLE.get_or_init(|| is_supported && !prefers_ipv4))
    }

    /// What an InetAddress has (getInetAddress_addr, getInet6Address_ipaddress and _scopeid).
    pub(crate) fn inet_address(&mut self, object: ju4) -> Result<Address> {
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

    pub(crate) fn check_pending(&mut self) -> Result<()> {
        match self.pending_exception.take() {
            Some(e) => Err(crate::runtime::errors::PendingException(e).into()),
            None => Ok(()),
        }
    }

    /// An object from the constructor without parameters.
    pub(super) fn construct(&mut self, class: &str) -> Result<GcRoot> {
        let object = self.new_instance(class)?;
        let object = self.gc_root(object);
        self.call_and_resolve_method(class, "<init>", "()V", &[Slot::obj_ref(object.get())])?;
        self.check_pending()?;
        Ok(object)
    }

    pub(super) fn new_array(&mut self, class: &str, len: usize) -> Result<GcRoot> {
        let array = vm!(self, heap).alloc_array(class, vec![Slot::NULL; len], len)?;
        Ok(self.gc_root(array))
    }

    pub(crate) fn set_element(&mut self, array: &GcRoot, i: usize, value: &GcRoot) -> Result<()> {
        vm!(self, heap).get_array_view(array.get())?.set(i, Slot::obj_ref(value.get()))
    }

    pub(super) fn new_byte_array(&mut self, bytes: &[u8]) -> Result<ju4> {
        vm!(self, heap).alloc_array("byte", bytes.iter().map(|&b| Slot::int(b as i8 as i32)).collect(), bytes.len())
    }

    pub(super) fn set_field(&mut self, object: &GcRoot, field: &str, value: Slot) -> Result<()> { vm!(self, heap).get_obj_view(object.get())?.put_field(field, value) }

    pub(super) fn set_reference(&mut self, object: &GcRoot, field: &str, value: &GcRoot) -> Result<()> { self.set_field(object, field, Slot::obj_ref(value.get())) }

    /// An object that another one has in this field.
    pub(super) fn part(&mut self, object: &GcRoot, field: &str) -> Result<GcRoot> {
        let part = vm!(self, heap).get_obj_view(object.get())?.get_field(field)?.as_ref();
        Ok(self.gc_root(part))
    }

    pub(crate) fn new_inet4_address(&mut self, address: [u8; 4]) -> Result<GcRoot> {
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
}
