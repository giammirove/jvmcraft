use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};
use log::warn;

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_io_filedescriptor(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("initIDs", "()V") => Self::nat_filedescriptor_init_i_ds,
      ("getHandle", "(I)J") => Self::nat_filedescriptor_get_handle,
      ("getAppend", "(I)Z") => Self::nat_filedescriptor_get_append,
      ("close0", "()V") => Self::nat_filedescriptor_close0,
      ("sync0", "()V") | ("sync", "()V") => Self::nat_filedescriptor_sync0,
      _ => Self::nat_filedescriptor,
    }
  }

  /// `("initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_filedescriptor_init_ids()
  }

  /// `("getHandle", "(I)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor_get_handle(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_handle(args)
  }

  /// `("getAppend", "(I)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor_get_append(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_append(args)
  }

  /// `("close0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor_close0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_filedescriptor_close0(args)
  }

  /// `("sync0", "()V") | ("sync", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor_sync0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_filedescriptor_sync0(args)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_filedescriptor(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/io/FileDescriptor".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  // private static native void initIDs();
  fn exec_native_filedescriptor_init_ids(&mut self) -> Result<types::Slot> {
    // No-op stub (for now)
    // fd = 0 for in
    // fd = 1 for out
    // fd = 2 for err
    Ok(types::Slot::NONE)
  }

  // private static native long getHandle(int);
  fn exec_native_get_handle(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd = args.params[0].as_int();

    // fd = 0 for in
    // fd = 1 for out
    // fd = 2 for err
    Ok(types::Slot::long(fd as i64))
  }

  // private static native boolean getAppend(int);
  fn exec_native_get_append(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("Default append mode = false");

    let _fd = args.params[0].as_int();

    Ok(types::Slot::int(false as i32))
  }

  // HotSpot: FileDescriptor.c Java_java_io_FileDescriptor_close0
  // Closes the underlying OS file descriptor. FileInputStream.close() and
  // FileOutputStream.close() funnel through here. Previously this only
  // reset the `fd` field to -1 without calling libc::close, which leaked
  // every FD ever opened by FileInputStream.open0 — exhausting the per-
  // process FD cap during workloads that read many small files (Minecraft
  // data-pack tag loading).
  fn exec_native_java_io_filedescriptor_close0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref(); // java/io/FileDescriptor

    let this = vm!(self, heap).get_obj_view(this_ref)?;
    let fd = this.get_field("fd")?.as_int();
    // Don't close the standard streams (0/1/2). HotSpot guards them too.
    if fd > 2 {
      let this = self.gc_root(this_ref);
      self.blocking_native(true, || unsafe { libc::close(fd) });
      return vm!(self, heap).get_obj_view(this.get())?.put_field("fd", types::Slot::int(-1)).map(|()| types::Slot::NONE);
    }
    this.put_field("fd", types::Slot::int(-1))?;

    Ok(types::Slot::NONE)
  }

  // private native void sync0(); (FileDescriptor.sync flushes to the device).
  // HotSpot calls fsync(2) and throws SyncFailedException on error.
  fn exec_native_java_io_filedescriptor_sync0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref(); // java/io/FileDescriptor
    let fd = vm!(self, heap).get_obj_view(this_ref)?.get_field("fd")?.as_int();
    if fd >= 0 && self.blocking_native(true, || unsafe { libc::fsync(fd) }) != 0 {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/io/SyncFailedException", "sync failed").0);
      return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }
}
