use crate::internal_error;
use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_sun_nio_ch_socketdispatcher(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("write0", "(Ljava/io/FileDescriptor;JI)I") => Self::nat_socketdispatcher_write0,
      ("read0", "(Ljava/io/FileDescriptor;JI)I") => Self::nat_socketdispatcher_read0,
      ("close0", "(Ljava/io/FileDescriptor;)V") => Self::nat_socketdispatcher_close0,
      _ => Self::nat_socketdispatcher,
    }
  }

  /// `("write0", "(Ljava/io/FileDescriptor;JI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_socketdispatcher_write0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_socketdispatcher_write0(args)
  }

  /// `("read0", "(Ljava/io/FileDescriptor;JI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_socketdispatcher_read0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_socketdispatcher_read0(args)
  }

  /// `("close0", "(Ljava/io/FileDescriptor;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_socketdispatcher_close0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_socketdispatcher_close0(args)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_socketdispatcher(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "sun/nio/ch/SocketDispatcher".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  fn exec_native_sun_nio_ch_socketdispatcher_write0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let length = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref(); // FileDescriptor

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    if !vm!(self, nativememory).is_valid(address) {
      internal_error!("SegmentationFault: invalid address 0x{:x}", address);
    }

    let bytes_written = self.blocking_native(true, || unsafe { libc::write(fd, address as *const libc::c_void, length as usize) }) as i32;

    let ret_value = types::Slot::int(bytes_written);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_socketdispatcher_read0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let length = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    if !vm!(self, nativememory).is_valid(address) {
      internal_error!("SegmentationFault: invalid address 0x{:x}", address);
    }

    let bytes_read = self.blocking_native(true, || unsafe { libc::read(fd, address as *mut libc::c_void, length as usize) }) as i32;

    // JDK convention: -1 for EOF, -2 for EAGAIN
    let ret = if bytes_read == 0 {
      -1 // EOF
    } else if bytes_read < 0 {
      let errno = crate::utils::errno();
      if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
        -2
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("read failed: {}", std::io::Error::last_os_error())).0); return Ok(types::Slot::NONE);
      }
    } else {
      bytes_read
    };

    let ret_value = types::Slot::int(ret);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_socketdispatcher_close0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    self.blocking_native(true, || unsafe { libc::close(fd) });
    Ok(types::Slot::NONE)
  }
}
