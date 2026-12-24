//! A page has no network interfaces.

use std::io::Error;

use super::{Interface, Result};

fn no_such_device<T>(what: &'static str) -> Result<T> { Err((what, Error::from_raw_os_error(libc::ENODEV))) }

pub(crate) fn interfaces(_ipv4: bool, _ipv6: bool) -> Result<Vec<Interface>> { Ok(vec![]) }
pub(crate) fn flags(_name: &str) -> Result<i32> { no_such_device("getFlags() failed") }
pub(crate) fn mtu(_name: &str) -> Result<i32> { no_such_device("ioctl(SIOCGIFMTU) failed") }
pub(crate) fn mac_address(_name: &str) -> Result<Option<[u8; 6]>> { no_such_device("ioctl(SIOCGIFHWADDR) failed") }
