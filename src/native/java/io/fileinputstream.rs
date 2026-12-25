use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};
use log::warn;
use std::ffi::CString;

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_java_io_fileinputstream(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("initIDs", "()V") => Self::nat_fileinputstream_init_i_ds,
      ("open0", "(Ljava/lang/String;)V") => Self::nat_fileinputstream_open0,
      ("read0", "()I") => Self::nat_fileinputstream_read0,
      ("readBytes", "([BII)I") => Self::nat_fileinputstream_read_bytes,
      ("skip0", "(J)J") => Self::nat_fileinputstream_skip0,
      ("available0", "()I") => Self::nat_fileinputstream_available0,
      ("length0", "()J") => Self::nat_fileinputstream_length0,
      ("position0", "()J") => Self::nat_fileinputstream_position0,
      ("isRegularFile0", "(Ljava/io/FileDescriptor;)Z") => Self::nat_fileinputstream_is_regular_file0,
      _ => Self::nat_fileinputstream,
    }
  }

  /// `("initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_init_ids()
  }

  /// `("open0", "(Ljava/lang/String;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_open0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_open0(args)
  }

  /// `("read0", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_read0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_read0(args)
  }

  /// `("readBytes", "([BII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_read_bytes(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_read_bytes(args)
  }

  /// `("skip0", "(J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_skip0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_skip0(args)
  }

  /// `("available0", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream_available0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_java_io_fileinputstream_available0(args)
  }

  /// getFD of io_util_md.c, for each class with a field `fd`; -1 if it was closed.
  fn file_descriptor_of(&mut self, stream: u64) -> Result<i32> {
    let fd_ref = vm!(self, heap).get_obj_view(stream)?.get_field("fd")?.as_ref();
    if fd_ref == 0 { return Ok(-1); }
    Ok(vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int())
  }

  fn throw_io(&mut self, message: &str) -> Result<types::Slot> {
    self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", message).0);
    Ok(types::Slot::NONE)
  }

  fn throw_last_io_error(&mut self) -> Result<types::Slot> {
    let message = crate::utils::error_string(crate::utils::errno());
    self.throw_io(&message)
  }

  /// `("length0", "()J")`, which RandomAccessFile has too.
  pub(crate) fn nat_fileinputstream_length0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, _name: &str, _type_str: &str) -> Result<types::Slot> {
    let fd = self.file_descriptor_of(args.recv().as_ref())?;
    if fd == -1 { return self.throw_io("Stream Closed"); }
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut status) } < 0 { return self.throw_last_io_error(); }
    // A block device says how large it is by the position of its end.
    if status.st_mode & libc::S_IFMT == libc::S_IFBLK {
      let (current, end) = unsafe { (libc::lseek(fd, 0, libc::SEEK_CUR), libc::lseek(fd, 0, libc::SEEK_END)) };
      if end == -1 || unsafe { libc::lseek(fd, current, libc::SEEK_SET) } == -1 { return self.throw_last_io_error(); }
      return Ok(types::Slot::long(end));
    }
    Ok(types::Slot::long(status.st_size))
  }

  /// `("position0", "()J")`
  fn nat_fileinputstream_position0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, _name: &str, _type_str: &str) -> Result<types::Slot> {
    let fd = self.file_descriptor_of(args.recv().as_ref())?;
    if fd == -1 { return self.throw_io("Stream Closed"); }
    match unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) } {
      -1 => self.throw_last_io_error(),
      position => Ok(types::Slot::long(position)),
    }
  }

  /// `("isRegularFile0", "(Ljava/io/FileDescriptor;)Z")`
  fn nat_fileinputstream_is_regular_file0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, _name: &str, _type_str: &str) -> Result<types::Slot> {
    let fd = self.file_descriptor_of(args.recv().as_ref())?;
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut status) } == -1 { return self.throw_last_io_error(); }
    Ok(types::Slot::int((status.st_mode & libc::S_IFMT == libc::S_IFREG) as i32))
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fileinputstream(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "java/io/FileInputStream".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  /// FileInputStream.available0() — 1:1 with HotSpot's io_util_md.c
  /// handleAvailable: for a char/fifo/socket fd use ioctl(FIONREAD); for a
  /// regular file return (size - current position) via fstat + lseek. Returns
  /// the count clamped to i32 (JNI narrows the jlong). Was hardcoded to 0,
  /// which broke InputStream.available() for every FileInputStream — including
  /// the FileInputStream that Class.getResourceAsStream opens for a class/data
  /// resource (readAllBytes still worked, but available()==0 broke code that
  /// pre-sizes buffers or checks availability; Mauve ObjectInputStream.
  /// ClassLoaderTest's MyClassLoader.defineClass relied on it).
  fn exec_native_java_io_fileinputstream_available0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref(); // java/io/FileInputStream
    let this = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    if fd < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Stream Closed").0);
      return Ok(types::Slot::NONE);
    }

    // fstat to classify the fd.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let mut size: i64 = -1;
    if unsafe { libc::fstat(fd, &mut st) } != -1 {
      let mode = st.st_mode & libc::S_IFMT;
      if mode == libc::S_IFCHR || mode == libc::S_IFIFO || mode == libc::S_IFSOCK {
        // Pipe/char/socket: ask the kernel how many bytes are ready.
        let mut n: libc::c_int = 0;
        let r = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) };
        if r >= 0 {
          let ret = types::Slot::int(n.max(0));
          return Ok(ret);
        }
      } else if mode == libc::S_IFREG {
        size = st.st_size;
      }
    }

    // Regular file (or fstat/ioctl fallthrough): available = size - current pos.
    let current = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    if current == -1 {
      let ret = types::Slot::int(0);
      return Ok(ret);
    }
    if size < current {
      size = unsafe { libc::lseek(fd, 0, libc::SEEK_END) };
      if size == -1 || unsafe { libc::lseek(fd, current, libc::SEEK_SET) } == -1 {
        let ret = types::Slot::int(0);
        return Ok(ret);
      }
    }

    // Clamp the jlong byte count to i32 as the JNI layer does.
    let avail = (size - current).clamp(0, i32::MAX as i64) as i32;
    let ret = types::Slot::int(avail);
    Ok(ret)
  }

  fn exec_native_java_io_fileinputstream_init_ids(&mut self) -> Result<types::Slot> {
    warn!("java/io/FileInputStream.initIDs not supported");
    // initIDs is ()V — no return value
    Ok(types::Slot::NONE)
  }

  fn exec_native_java_io_fileinputstream_open0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let filepath_ref = args.params[0].as_ref(); // String
    let this_ref = args.recv().as_ref(); // java/io/FileInputStream

    let filepath = vm!(self, heap).get_string(filepath_ref)?;

    let c_path = CString::new(filepath.clone())?;

    let this = self.gc_root(this_ref);
    let fd = self.blocking_native(true, || unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY) });
    let this = vm!(self, heap).get_obj_view(this.get())?;

    if fd < 0 {
      let msg = format!("{} ({})", filepath, crate::utils::error_string(crate::utils::errno()));
      self.pending_exception = Some(self.alloc_exception_msg("java/io/FileNotFoundException", &msg).0); return Ok(types::Slot::NONE);
    }

    // HotSpot rejects directories at open time (open(2) on a dir succeeds on
    // Unix, but read(2) would fail): fstat and, if a directory, close + throw
    // FileNotFoundException "<path> (Is a directory)".
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } == 0
      && (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
    {
      self.blocking_native(true, || unsafe { libc::close(fd) });
      let msg = format!("{} (Is a directory)", filepath);
      self.pending_exception = Some(self.alloc_exception_msg("java/io/FileNotFoundException", &msg).0); return Ok(types::Slot::NONE);
    }

    let fd_ref = this.get_field("fd")?.as_ref(); // java/io/FileDescriptor
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;

    fd_obj.put_field("fd", types::Slot::int(fd))?;

    Ok(types::Slot::NONE)
  }

  fn exec_native_java_io_fileinputstream_read_bytes(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    self.io_read_bytes(args.recv().as_ref(), args.params[0].as_ref(), args.params[1].as_int(), args.params[2].as_int())
  }

  /// FileInputStream.skip0(long n) — HotSpot lseeks SEEK_CUR by n and returns
  /// the number of bytes actually skipped (end - cur).
  fn exec_native_java_io_fileinputstream_skip0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let to_skip = args.params[0].as_long();
    let this_ref = args.recv().as_ref(); // java/io/FileInputStream

    let this = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    if fd < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Stream Closed").0);
      return Ok(types::Slot::NONE);
    }

    let cur = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    if cur < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Seek error").0);
      return Ok(types::Slot::NONE);
    }
    let end = unsafe { libc::lseek(fd, to_skip, libc::SEEK_CUR) };
    if end < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Seek error").0);
      return Ok(types::Slot::NONE);
    }

    let ret = types::Slot::long((end - cur) as i64);
    Ok(ret)
  }

  fn exec_native_java_io_fileinputstream_read0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    self.io_read_single(args.recv().as_ref())
  }
}
