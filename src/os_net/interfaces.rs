//! Network interfaces, for java.net.NetworkInterface: libnet's NetworkInterface.c and net_util_md.c
//! without the Java part. All of it runs in native code (`JavaThread::blocking_native`).

use std::io::Error;

use super::Address;

#[cfg(target_os = "linux")]
#[path = "interfaces_linux.rs"]
mod system;
#[cfg(target_os = "emscripten")]
#[path = "interfaces_web.rs"]
mod system;

pub(crate) use system::*;

/// What went wrong, and the text that the JDK gives with it.
pub(crate) type NetError = (&'static str, Error);
type Result<T> = std::result::Result<T, NetError>;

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
