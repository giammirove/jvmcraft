use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};
use log::warn;

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_jdk_net_macos(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("keepAliveOptionsSupported0", "()Z") | ("ipDontFragmentSupported0", "()Z") => Self::nat_macos_keep_alive_options_supported0,
      _ => Self::nat_macos,
    }
  }

  /// `("keepAliveOptionsSupported0", "()Z") | ("ipDontFragmentSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_macos_keep_alive_options_supported0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    warn!("jdk/net/MacOSXSocketOptions.{} not supported", name);
    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_macos(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "jdk/net/MacOSXSocketOptions".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }
}
