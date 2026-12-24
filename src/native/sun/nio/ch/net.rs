use crate::runtime::{errors, jvm::*, types};
use color_eyre::eyre::{eyre, Result};
use log::{debug, warn};
use std::{io::Error, net::Ipv4Addr};

const IPV4: u16 = 1;

impl JavaThread {
  /// Link-time native lookup (HotSpot NativeLookup): selects the handler
  /// once per call site; the site caches the returned entry.
  #[allow(unused_variables)]
  pub(crate) fn lookup_sun_nio_ch_net(_class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    match (name, type_str) {
      ("initIDs", "()V") => Self::nat_net_init_i_ds,
      ("pollinValue", "()S") => Self::nat_net_pollin_value,
      ("polloutValue", "()S") => Self::nat_net_pollout_value,
      ("pollerrValue", "()S") => Self::nat_net_pollerr_value,
      ("pollhupValue", "()S") => Self::nat_net_pollhup_value,
      ("pollnvalValue", "()S") => Self::nat_net_pollnval_value,
      ("pollconnValue", "()S") => Self::nat_net_pollconn_value,
      ("isExclusiveBindAvailable", "()I") => Self::nat_net_is_exclusive_bind_available,
      ("isIPv6Available0", "()Z") => Self::nat_net_is_i_pv6_available0,
      ("isReusePortAvailable0", "()Z") => Self::nat_net_is_reuse_port_available0,
      ("socket0", "(ZZZZ)I") => Self::nat_net_socket0,
      ("connect0", "(ZLjava/io/FileDescriptor;Ljava/net/InetAddress;I)I") => Self::nat_net_connect0,
      ("bind0", "(Ljava/io/FileDescriptor;ZZLjava/net/InetAddress;I)V") => Self::nat_net_bind0,
      ("listen", "(Ljava/io/FileDescriptor;I)V") => Self::nat_net_listen,
      ("accept", "(Ljava/io/FileDescriptor;Ljava/io/FileDescriptor;[Ljava/net/InetSocketAddress;)I") => Self::nat_net_accept,
      ("localInetAddress", "(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;") => Self::nat_net_local_inet_address,
      ("localPort", "(Ljava/io/FileDescriptor;)I") => Self::nat_net_local_port,
      ("getIntOption0", "(Ljava/io/FileDescriptor;ZII)I") => Self::nat_net_get_int_option0,
      ("setIntOption0", "(Ljava/io/FileDescriptor;ZIIIZ)V") => Self::nat_net_set_int_option0,
      ("shouldSetBothIPv4AndIPv6Options0", "()Z") => Self::nat_net_should_set_both_i_pv4_and_i_pv6_options0,
      ("canIPv6SocketJoinIPv4Group0", "()Z") |
      ("canJoin6WithIPv4Group0", "()Z") |
      ("canUseIPv6OptionsWithIPv4LocalAddress0", "()Z") => Self::nat_net_can_i_pv6_socket_join_i_pv4_group0,
      ("available", "(Ljava/io/FileDescriptor;)I") => Self::nat_net_available,
      ("shutdown", "(Ljava/io/FileDescriptor;I)V") => Self::nat_net_shutdown,
      ("poll", "(Ljava/io/FileDescriptor;IJ)I") => Self::nat_net_poll,
      // HotSpot Net.c Java_sun_nio_ch_Net_pollConnect: poll(POLLOUT) then
      // getsockopt(SO_ERROR) to learn whether the nonblocking connect finished.
      ("pollConnect", "(Ljava/io/FileDescriptor;J)Z") => Self::nat_net_poll_connect,
      ("remotePort", "(Ljava/io/FileDescriptor;)I") => Self::nat_net_remote_port,
      ("remoteInetAddress", "(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;") => Self::nat_net_remote_inet_address,
      _ => Self::nat_net,
    }
  }

  /// `("initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_net_init_ids()
  }

  /// `("pollinValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollin_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollin_value()
  }

  /// `("polloutValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollout_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollout_value()
  }

  /// `("pollerrValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollerr_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollerr_value()
  }

  /// `("pollhupValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollhup_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollhup_value()
  }

  /// `("pollnvalValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollnval_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollnval_value()
  }

  /// `("pollconnValue", "()S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_pollconn_value(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_pollconn_value()
  }

  /// `("isExclusiveBindAvailable", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_is_exclusive_bind_available(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_is_exclusive_bind_available()
  }

  /// `("isIPv6Available0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_is_i_pv6_available0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_is_ipv6_available()
  }

  /// `("isReusePortAvailable0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_is_reuse_port_available0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_is_reuse_port_available()
  }

  /// `("socket0", "(ZZZZ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_socket0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_socket0(args)
  }

  /// `("connect0", "(ZLjava/io/FileDescriptor;Ljava/net/InetAddress;I)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_connect0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_connect0(args)
  }

  /// `("bind0", "(Ljava/io/FileDescriptor;ZZLjava/net/InetAddress;I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_bind0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_bind0(args)
  }

  /// `("listen", "(Ljava/io/FileDescriptor;I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_listen(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_listen(args)
  }

  /// `("accept", "(Ljava/io/FileDescriptor;Ljava/io/FileDescriptor;[Ljava/net/InetSocketAddress;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_accept(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_accept(args)
  }

  /// `("localInetAddress", "(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_local_inet_address(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_localinetaddress(args)
  }

  /// `("localPort", "(Ljava/io/FileDescriptor;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_local_port(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_localport(args)
  }

  /// `("getIntOption0", "(Ljava/io/FileDescriptor;ZII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_get_int_option0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_get_int_option0(args)
  }

  /// `("setIntOption0", "(Ljava/io/FileDescriptor;ZIIIZ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_set_int_option0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_set_int_option0(args)
  }

  /// `("shouldSetBothIPv4AndIPv6Options0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_should_set_both_i_pv4_and_i_pv6_options0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // false on macOS, true on Linux
    let ret = types::Slot::int(0);
    Ok(ret)
  }

  /// `("canIPv6SocketJoinIPv4Group0", "()Z") | ("canJoin6WithIPv4Group0", "()Z") | ("canUseIPv6OptionsWithIPv4LocalAddress0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_can_i_pv6_socket_join_i_pv4_group0(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // true on macOS
    let ret = types::Slot::int(1);
    Ok(ret)
  }

  /// `("available", "(Ljava/io/FileDescriptor;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_available(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref();
    let fd = vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int();
    let mut bytes: libc::c_int = 0;
    loop {
      if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut bytes) } >= 0 {
        let ret = types::Slot::int(bytes.max(0));
        return Ok(ret);
      }
      let error = Error::last_os_error();
      if error.kind() != std::io::ErrorKind::Interrupted {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/net/SocketException", &format!("ioctl FIONREAD failed: {error}"),
        ).0);
        return Ok(types::Slot::NONE);
      }
    }
  }

  /// `("shutdown", "(Ljava/io/FileDescriptor;I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_shutdown(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_shutdown(args)
  }

  /// `("poll", "(Ljava/io/FileDescriptor;IJ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_poll(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_poll(args)
  }

  /// `("pollConnect", "(Ljava/io/FileDescriptor;J)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_poll_connect(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let timeout = args.params[1].as_long();
    let fd_ref = args.params[0].as_ref();
    let fd = vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int();
    let mut poller = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
    let timeout_ms: i32 = timeout.clamp(-1, i32::MAX as i64) as i32;
    let result = self.blocking_native(true, || unsafe { libc::poll(&mut poller, 1, timeout_ms) });
    let ret = if result > 0 {
      let mut error: libc::c_int = 0;
      let mut n = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
      crate::utils::set_errno(0);
      let rc = unsafe {
        libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_ERROR,
          &mut error as *mut _ as *mut libc::c_void, &mut n)
      };
      let sock_err = if rc < 0 { crate::utils::errno() }
                     else if error != 0 { error }
                     else if (poller.revents & libc::POLLHUP) != 0 { libc::ENOTCONN }
                     else { 0 };
      if sock_err != 0 {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/net/SocketException",
          &format!("connect failed: errno {}", sock_err)).0);
        return Ok(types::Slot::NONE);
      }
      (poller.revents & libc::POLLOUT) != 0
    } else if result < 0 {
      let errno = crate::utils::errno();
      if errno == libc::EINTR {
        false
      } else {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/net/SocketException",
          &format!("poll failed: errno {}", errno)).0);
        return Ok(types::Slot::NONE);
      }
    } else {
      false
    };
    let ret_value = types::Slot::int(ret as i32);
    Ok(ret_value)
  }

  /// `("remotePort", "(Ljava/io/FileDescriptor;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_remote_port(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_remote_port(args)
  }

  /// `("remoteInetAddress", "(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net_remote_inet_address(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_sun_nio_ch_remote_inetaddress(args)
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_net(&mut self, args: &crate::native::native_args::NativeArgs, _class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(eyre!(errors::InternalError::NativeNotImplemented(
            "sun/nio/ch/Net".to_string(),
            name.to_owned(),
            type_str.to_owned()
          )))
  }

  fn exec_native_sun_nio_ch_net_init_ids(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.initIDs not supported");
    // initIDs is ()V — no return value
    Ok(types::Slot::NONE)
  }

  fn exec_native_sun_nio_ch_pollin_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.pollinValue fixed value");

    let ret_value = types::Slot::int(0x1);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_pollout_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.polloutValue fixed value");

    let ret_value = types::Slot::int(0x4);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_pollerr_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.pollerrValue fixed value");

    let ret_value = types::Slot::int(0x8);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_pollhup_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.pollhupValue fixed value");

    let ret_value = types::Slot::int(0x10);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_pollnval_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.pollnvalValue fixed value");

    let ret_value = types::Slot::int(0x20);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_pollconn_value(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.pollconnValue fixed value");

    // same as POLLOUT
    let ret_value = types::Slot::int(0x4);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_is_exclusive_bind_available(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.isExclusiveBindAvailable not supported");

    let ret_value = types::Slot::int(-1);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_is_ipv6_available(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.isIPv6Available0 not supported");

    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_is_reuse_port_available(&mut self) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.isReusePortAvailable0 not supported");

    let ret_value = types::Slot::int(false as i32);
    Ok(ret_value)
  }

  //private static native int socket0(boolean preferIPv6, boolean stream, boolean reuse,
  //                              boolean fastLoopback);
  fn exec_native_sun_nio_ch_socket0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    eprintln!("[NET] socket0 called");
    let _fast_loopback = args.params[3].as_int() != 0;
    let reuse = args.params[2].as_int() != 0;
    let is_stream = args.params[1].as_int() != 0;
    let is_ipv6 = args.params[0].as_int() != 0;

    // TODO: IPv6 not supported
    assert!(!is_ipv6);

    let domain = if is_ipv6 {
      libc::AF_INET6
    } else {
      libc::AF_INET
    };
    let sock_type = if is_stream {
      libc::SOCK_STREAM
    } else {
      libc::SOCK_DGRAM
    };

    // Create the socket
    let fd = unsafe { libc::socket(domain, sock_type, 0) };
    if fd < 0 {
      return Err(Error::last_os_error().into());
    }

    // Set SO_REUSEADDR if requested
    if reuse {
      let yes: i32 = 1;
      let ret = unsafe {
        libc::setsockopt(
          fd,
          libc::SOL_SOCKET,
          libc::SO_REUSEADDR,
          &yes as *const _ as *const _,
          std::mem::size_of_val(&yes) as u32,
        )
      };
      if ret < 0 {
        return Err(Error::last_os_error().into());
      }
    }

    let ret_value = types::Slot::int(fd);
    Ok(ret_value)
  }

  //private static native int connect0(boolean preferIPv6,
  //                               FileDescriptor fd,
  //                               InetAddress remote,
  //                               int remotePort)
  fn exec_native_sun_nio_ch_connect0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    warn!("sun/nio/ch/Net.connect0 is in blocking mode");
    let remote_port = args.params[3].as_int();
    let inetaddr_ref = args.params[2].as_ref(); // InetAddress
    let fd_ref = args.params[1].as_ref(); // FileDescriptor
    let _is_ipv6 = args.params[0].as_int() != 0;

    assert!(!_is_ipv6);

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let inetaddr_obj = vm!(self, heap).get_obj_view(inetaddr_ref)?;
    let holder_ref = inetaddr_obj.get_field("holder")?.as_ref();
    let holder = vm!(self, heap).get_obj_view(holder_ref)?;
    debug!("{}", inetaddr_obj);
    let addr = holder.get_field("address")?.as_int();

    let ipv4_addr = Ipv4Addr::from(addr.to_be_bytes());

    let sockaddr = libc::sockaddr_in {
      #[cfg(target_os = "macos")]
      sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
      sin_family: libc::AF_INET as _,
      sin_port: libc::htons(remote_port as u16),
      sin_addr: libc::in_addr {
        s_addr: u32::from(ipv4_addr).to_be(),
      },
      sin_zero: [0; 8],
    };

    let conn_ret = self.blocking_native(true, || unsafe { libc::connect(fd, &sockaddr as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_in>() as u32) });

    let ret_value = if conn_ret == 0 {
      types::Slot::int(1) // no errors
    } else {
      let errno = crate::utils::errno();
      if errno == libc::EINPROGRESS {
        types::Slot::int(0)
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("Socket Connection failed: {}", errno)).0); return Ok(types::Slot::NONE);
      }
    };

    Ok(ret_value)
  }

  // getIntOption0(FileDescriptor fd, boolean mayNeedConversion, int level, int opt)
  fn exec_native_sun_nio_ch_get_int_option0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let opt = args.params[3].as_int();
    let level = args.params[2].as_int();
    let _may_need_conversion = args.params[1].as_int() != 0;
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let mut value: i32 = 0;
    let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
    let ret = unsafe {
      libc::getsockopt(
        fd,
        level,
        opt,
        &mut value as *mut _ as *mut libc::c_void,
        &mut len,
      )
    };

    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("getsockopt failed: {}", std::io::Error::last_os_error())).0); return Ok(types::Slot::NONE);
    }

    let ret_value = types::Slot::int(value);
    Ok(ret_value)
  }

  // bind0(FileDescriptor fd, boolean preferIPv6, boolean useExclBind, InetAddress addr, int port)
  fn exec_native_sun_nio_ch_bind0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    eprintln!("[NET] bind0 called");
    let port = args.params[4].as_int();
    let inetaddr_ref = args.params[3].as_ref();
    let _use_excl_bind = args.params[2].as_int() != 0;
    let _prefer_ipv6 = args.params[1].as_int() != 0;
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let inetaddr_obj = vm!(self, heap).get_obj_view(inetaddr_ref)?;
    let holder_ref = inetaddr_obj.get_field("holder")?.as_ref();
    let holder = vm!(self, heap).get_obj_view(holder_ref)?;
    let addr = holder.get_field("address")?.as_int();

    let ipv4_addr = Ipv4Addr::from(addr.to_be_bytes());

    let sockaddr = libc::sockaddr_in {
      #[cfg(target_os = "macos")]
      sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
      sin_family: libc::AF_INET as _,
      sin_port: libc::htons(port as u16),
      sin_addr: libc::in_addr {
        s_addr: u32::from(ipv4_addr).to_be(),
      },
      sin_zero: [0; 8],
    };

    let ret = unsafe {
      libc::bind(
        fd,
        &sockaddr as *const _ as *const libc::sockaddr,
        std::mem::size_of::<libc::sockaddr_in>() as u32,
      )
    };

    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("bind failed: {}", std::io::Error::last_os_error())).0); return Ok(types::Slot::NONE);
    }

    Ok(types::Slot::NONE)
  }

  // listen(FileDescriptor fd, int backlog)
  fn exec_native_sun_nio_ch_listen(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    eprintln!("[NET] listen called");
    let backlog = args.params[1].as_int();
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let ret = unsafe { libc::listen(fd, backlog) };

    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("listen failed: {}", std::io::Error::last_os_error())).0); return Ok(types::Slot::NONE);
    }

    Ok(types::Slot::NONE)
  }

  // accept(FileDescriptor ssfd, FileDescriptor newfd, InetSocketAddress[] isaa)
  fn exec_native_sun_nio_ch_accept(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let isaa_ref = args.params[2].as_ref();
    let newfd_ref = args.params[1].as_ref();
    let ssfd_ref = args.params[0].as_ref();

    let ssfd_obj = vm!(self, heap).get_obj_view(ssfd_ref)?;
    let ssfd = ssfd_obj.get_field("fd")?.as_int();

    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;

    // Blocking accept: waits (potentially forever) for an inbound connection.
    // Route through the blocking-native choke point so the accepting thread is
    // safepoint-safe and a STW GC coordinator never waits on it.
    let addrp = &mut addr as *mut _ as *mut libc::sockaddr;
    let lenp = &mut len as *mut libc::socklen_t;
    // newfd/isaa are written after the wait; a copying GC may run while this
    // thread is safepoint-safe, so hold them through roots (JNI local handles
    // in libnio Net.c accept) and re-resolve afterwards.
    let newfd_root = self.gc_root(newfd_ref);
    let isaa_root = self.gc_root(isaa_ref);
    // As libnio Net.c: accept, ignoring ECONNABORTED; errno captured at once.
    let (client_fd, errno) = loop {
      let fd = self.blocking_native(true, || unsafe { libc::accept(ssfd, addrp, lenp) });
      let e = if fd >= 0 { 0 } else { crate::utils::errno() };
      if e != libc::ECONNABORTED { break (fd, e); }
    };
    let newfd_ref = newfd_root.get();

    if client_fd < 0 {
      // Non-blocking socket with nothing pending (NioSocketImpl's timed accept
      // parks and retries) / interrupted: IOStatus codes, not exceptions.
      if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
        return Ok(types::Slot::int(-2));
      }
      if errno == libc::EINTR {
        return Ok(types::Slot::int(-3));
      }
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("Accept failed: {}", std::io::Error::from_raw_os_error(errno))).0); return Ok(types::Slot::NONE);
    }

    // Set the new fd
    let newfd_obj = vm!(self, heap).get_obj_view(newfd_ref)?;
    newfd_obj.put_field("fd", types::Slot::int(client_fd))?;

    // Build InetSocketAddress from the accepted connection
    let port = libc::ntohs(addr.sin_port);
    let ipv4_int = addr.sin_addr.s_addr.to_be();
    let ipv4_addr = Ipv4Addr::from(ipv4_int);
    let address_str = format!("{}", ipv4_addr);

    for class in ["java/net/Inet4Address", "java/net/InetAddress$InetAddressHolder", "java/net/InetSocketAddress",
      "java/net/InetSocketAddress$InetSocketAddressHolder"] { self.init_class(class)?; }
    let holder_ref = vm!(self, heap)
      .alloc_obj( vm_mut!(self, class_loader), "java/net/InetAddress$InetAddressHolder")?;
    let hostname_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &address_str)?;
    let holder = vm!(self, heap).get_obj_view(holder_ref)?;
    holder.put_field("originalHostName", types::Slot::obj_ref(hostname_ref))?;
    holder.put_field("hostName", types::Slot::obj_ref(hostname_ref))?;
    holder.put_field("address", types::Slot::int(ipv4_int as i32))?;
    holder.put_field("family", types::Slot::int(IPV4 as i32))?;

    let inet4addr_ref = vm!(self, heap)
      .alloc_obj( vm_mut!(self, class_loader), "java/net/Inet4Address")?;
    let inet4addr_obj = vm!(self, heap).get_obj_view(inet4addr_ref)?;
    inet4addr_obj.put_field("holder", types::Slot::obj_ref(holder_ref))?;

    // Create InetSocketAddress and store in the array
    let isa_ref = vm!(self, heap)
      .alloc_obj( vm_mut!(self, class_loader), "java/net/InetSocketAddress")?;
    let isa_holder_ref = vm!(self, heap)
      .alloc_obj( vm_mut!(self, class_loader), "java/net/InetSocketAddress$InetSocketAddressHolder")?;
    let isa_holder = vm!(self, heap).get_obj_view(isa_holder_ref)?;
    isa_holder.put_field("addr", types::Slot::obj_ref(inet4addr_ref))?;
    isa_holder.put_field("port", types::Slot::int(port as i32))?;

    let isa_obj = vm!(self, heap).get_obj_view(isa_ref)?;
    isa_obj.put_field("holder", types::Slot::obj_ref(isa_holder_ref))?;

    // Store in the InetSocketAddress[] array at index 0
    let isaa = vm!(self, heap).get_array_view(isaa_root.get())?;
    isaa.set(0, types::Slot::obj_ref(isa_ref))?;

    let ret_value = types::Slot::int(client_fd);
    Ok(ret_value)
  }

  fn fd_to_sockaddr(&mut self, fd: i32) -> Result<libc::sockaddr_in> {
    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;

    let res =
      unsafe { libc::getsockname(fd, &mut addr as *mut _ as *mut libc::sockaddr, &mut len) };

    if res < 0 {
      let exc = self.alloc_exception_msg("java/io/IOException", &format!("GetSockName failed : {}", res));
      self.pending_exception = Some(exc.0); return Err(eyre!(exc));
    }

    Ok(addr)
  }

  fn fd_to_java_inetaddress(&mut self, fd: i32) -> Result<types::Slot> {
    for class in ["java/net/Inet4Address", "java/net/InetAddress$InetAddressHolder"] { self.init_class(class)?; }
    let addr = self.fd_to_sockaddr(fd)?;

    let inetaddr_ret = if addr.sin_family == libc::AF_INET as libc::sa_family_t {
      let ipv4_int = addr.sin_addr.s_addr.to_be();
      let ipv4_addr = Ipv4Addr::from(ipv4_int);
      let address_str = format!("{}", ipv4_addr);
      let holder_ref = vm!(self, heap)
        .alloc_obj(
      vm_mut!(self, class_loader),
          "java/net/InetAddress$InetAddressHolder",
        )?;
      let hostname_ref = vm!(self, heap)
        .alloc_string( vm_mut!(self, class_loader), &address_str)?;

      let holder = vm!(self, heap).get_obj_view(holder_ref)?;
      debug!("{}", holder);
      holder.put_field("originalHostName", types::Slot::obj_ref(hostname_ref))?;
      holder.put_field("hostName", types::Slot::obj_ref(hostname_ref))?;
      holder.put_field("address", types::Slot::int(ipv4_int as i32))?;
      holder.put_field("family", types::Slot::int(IPV4 as i32))?;

      let inet4addr_ref = vm!(self, heap)
        .alloc_obj( vm_mut!(self, class_loader), "java/net/Inet4Address")?;
      let inet4addr_obj = vm!(self, heap).get_obj_view(inet4addr_ref)?;
      inet4addr_obj.put_field("holder", types::Slot::obj_ref(holder_ref))?;

      types::Slot::obj_ref(inet4addr_ref)
    } else {
      panic!("family not available {}", addr.sin_family);
    };
    Ok(inetaddr_ret)
  }

  fn exec_native_sun_nio_ch_localinetaddress(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref(); // FileDescriptor

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let inetaddr_ref = self.fd_to_java_inetaddress(fd)?;

    let ret_value = inetaddr_ref;
    Ok(ret_value)
  }

  fn exec_native_sun_nio_ch_localport(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref(); // FileDescriptor

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let addr = self.fd_to_sockaddr(fd)?;
    let port = libc::ntohs(addr.sin_port);

    let ret_value = types::Slot::int(port as i32);
    Ok(ret_value)
  }

  // setIntOption0(FileDescriptor fd, boolean mayNeedConversion, int level, int opt, int arg, boolean isIPv6)
  fn exec_native_sun_nio_ch_set_int_option0(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let _is_ipv6 = args.params[5].as_int() != 0;
    let arg = args.params[4].as_int();
    let opt = args.params[3].as_int();
    let level = args.params[2].as_int();
    let _may_need_conversion = args.params[1].as_int() != 0;
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let ret = if level == libc::SOL_SOCKET && opt == libc::SO_LINGER {
      let linger = libc::linger {
        l_onoff: if arg >= 0 { 1 } else { 0 },
        l_linger: if arg >= 0 { arg } else { 0 },
      };
      unsafe {
        libc::setsockopt(fd, level, opt, &linger as *const _ as *const _, std::mem::size_of::<libc::linger>() as libc::socklen_t)
      }
    } else {
      unsafe {
        libc::setsockopt(fd, level, opt, &arg as *const _ as *const _, std::mem::size_of::<i32>() as libc::socklen_t)
      }
    };

    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &format!("setsockopt failed: {}", std::io::Error::last_os_error())).0);
      return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  // shutdown(FileDescriptor fd, int how)
  fn exec_native_sun_nio_ch_shutdown(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let how = args.params[1].as_int();
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let ret = unsafe { libc::shutdown(fd, how) };
    if ret < 0 {
      let errno = crate::utils::errno();
      if errno != libc::ENOTCONN {
        self.pending_exception = Some(self.alloc_exception_msg("java/net/SocketException", &format!("shutdown failed: {}", std::io::Error::last_os_error())).0);
        return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  // poll(FileDescriptor fd, int events, long timeout)
  fn exec_native_sun_nio_ch_poll(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let timeout = args.params[2].as_long();
    let events = args.params[1].as_int();
    let fd_ref = args.params[0].as_ref();

    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let timeout_ms = if timeout < -1 { -1 } else if timeout > i32::MAX as i64 { i32::MAX } else { timeout as i32 };

    let mut pfd = libc::pollfd {
      fd,
      events: events as i16,
      revents: 0,
    };

    // poll can block up to `timeout_ms` — or forever when timeout_ms == -1.
    // Safepoint-safe across the wait so a STW GC never stalls on this thread.
    let pfdp = &mut pfd as *mut libc::pollfd;
    let ret = self.blocking_native(true, || unsafe { libc::poll(pfdp, 1, timeout_ms) });
    let result = if ret >= 0 {
      pfd.revents as i32
    } else {
      let errno = crate::utils::errno();
      if errno == libc::EINTR { 0 }
      else {
        self.pending_exception = Some(self.alloc_exception_msg("java/net/SocketException", &format!("poll failed: {}", std::io::Error::last_os_error())).0);
        return Ok(types::Slot::NONE);
      }
    };

    let ret_value = types::Slot::int(result);
    Ok(ret_value)
  }

  // remotePort(FileDescriptor fd)
  fn exec_native_sun_nio_ch_remote_port(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let ret = unsafe { libc::getpeername(fd, &mut addr as *mut _ as *mut libc::sockaddr, &mut len) };
    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/net/SocketException", &format!("getpeername failed: {}", std::io::Error::last_os_error())).0);
      return Ok(types::Slot::NONE);
    }
    let port = libc::ntohs(addr.sin_port);

    let ret_value = types::Slot::int(port as i32);
    Ok(ret_value)
  }

  // remoteInetAddress(FileDescriptor fd)
  fn exec_native_sun_nio_ch_remote_inetaddress(&mut self, args: &crate::native::native_args::NativeArgs) -> Result<types::Slot> {
    let mut fd_ref = args.params[0].as_ref();
    for class in ["java/net/Inet4Address", "java/net/InetAddress$InetAddressHolder"] { [fd_ref] = self.init_class_with(class, [fd_ref])?; }
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();

    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let ret = unsafe { libc::getpeername(fd, &mut addr as *mut _ as *mut libc::sockaddr, &mut len) };
    if ret < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/net/SocketException", &format!("getpeername failed: {}", std::io::Error::last_os_error())).0);
      return Ok(types::Slot::NONE);
    }

    let ipv4_int = addr.sin_addr.s_addr.to_be();
    let ipv4_addr = Ipv4Addr::from(ipv4_int);
    let address_str = format!("{}", ipv4_addr);

    let holder_ref = vm!(self, heap)
      .alloc_obj(vm_mut!(self, class_loader), "java/net/InetAddress$InetAddressHolder")?;
    let hostname_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &address_str)?;
    let holder = vm!(self, heap).get_obj_view(holder_ref)?;
    holder.put_field("originalHostName", types::Slot::obj_ref(hostname_ref))?;
    holder.put_field("hostName", types::Slot::obj_ref(hostname_ref))?;
    holder.put_field("address", types::Slot::int(ipv4_int as i32))?;
    holder.put_field("family", types::Slot::int(IPV4 as i32))?;

    let inet4addr_ref = vm!(self, heap)
      .alloc_obj(vm_mut!(self, class_loader), "java/net/Inet4Address")?;
    let inet4addr_obj = vm!(self, heap).get_obj_view(inet4addr_ref)?;
    inet4addr_obj.put_field("holder", types::Slot::obj_ref(holder_ref))?;

    let ret_value = types::Slot::obj_ref(inet4addr_ref);
    Ok(ret_value)
  }
}
