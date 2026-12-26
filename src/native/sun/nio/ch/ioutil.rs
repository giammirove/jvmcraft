#![cfg(target_os = "linux")]

use crate::runtime::{jvm::*, types};
use color_eyre::eyre::Result;

impl JavaThread {
  /// Link-time native lookup for sun/nio/ch/IOUtil natives not matched by a
  /// specific pattern in `lookup_builtin_native`: reported as missing.
  pub(crate) fn lookup_sun_nio_ch_ioutil(_class_name: &str, _name: &str, _type_str: &str) -> crate::native::native_args::NativeFn {
    Self::nat_sun_nio_ch_ioutil
  }

  fn nat_sun_nio_ch_ioutil(&mut self, _args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(Self::native_miss("sun/nio/ch/IOUtil", name, type_str))
  }
}
