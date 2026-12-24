use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};
use log::warn;

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_jdk_net_linux(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("quickAckSupported0", "()Z") => Self::nat_linux_quick_ack_supported0,
      ("keepAliveOptionsSupported0", "()Z") => Self::nat_linux_keep_alive_options_supported0,
      ("incomingNapiIdSupported0", "()Z") => Self::nat_linux_incoming_napi_id_supported0,
      _ => Self::nat_linux,
    }
  }

  /// `("quickAckSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_quick_ack_supported0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_jdk_net_linux_quick_ack()
  }

  /// `("keepAliveOptionsSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_keep_alive_options_supported0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_jdk_net_linux_keep_alive()
  }

  /// `("incomingNapiIdSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_incoming_napi_id_supported0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_jdk_net_linux_incoming_napi()
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "jdk/net/LinuxSocketOptions".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  pub(crate) fn exec_native_jdk_net_linux_quick_ack(&mut self) -> Result<types::Slot> {
    warn!("jdk/net/LinuxSocketOptions.quickAckSupported0 not supported");

    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }

  pub(crate) fn exec_native_jdk_net_linux_keep_alive(&mut self) -> Result<types::Slot> {
    warn!("jdk/net/LinuxSocketOptions.keepAliveOptionsSupported0 not supported");

    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }

  pub(crate) fn exec_native_jdk_net_linux_incoming_napi(&mut self) -> Result<types::Slot> {
    warn!("jdk/net/LinuxSocketOptions.incomingNapiIdSupported0 not supported");

    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }
}
