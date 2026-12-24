//! Reading, writing and mapping files, and sockets: libnio's UnixFileDispatcherImpl.c, SocketDispatcher.c
//! and DatagramDispatcher.c.

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{error_string, errno};

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const FILE_DISPATCHER: &str = "sun/nio/ch/UnixFileDispatcherImpl";
const SOCKET_DISPATCHER: &str = "sun/nio/ch/SocketDispatcher";
const DATAGRAM_DISPATCHER: &str = "sun/nio/ch/DatagramDispatcher";

/// The modes of UnixFileDispatcherImpl.
const MAP_RO: i32 = 0;
const MAP_RW: i32 = 1;
const MAP_PV: i32 = 2;

/// IOStatus
const IOS_EOF: i32 = -1;
const IOS_UNAVAILABLE: i32 = -2;
const IOS_INTERRUPTED: i32 = -3;

/// Of Linux and macOS.
const IOV_MAX: usize = 1024;

/// The address and length in two parameters.
pub(crate) fn range(args: &NativeArgs, first: usize) -> (*mut libc::c_void, usize) {
    (args.params[first].as_long() as *mut libc::c_void, args.params[first + 1].as_long() as usize)
}

/// A message in several buffers.
fn message(buffers: *mut libc::c_void, count: usize) -> libc::msghdr {
    // SAFETY: zeros are a message without address and data.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = buffers.cast();
    message.msg_iovlen = count.min(IOV_MAX) as _;
    message
}

impl JavaThread {
    pub(crate) fn lookup_files(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            (FILE_DISPATCHER | SOCKET_DISPATCHER, "read0") => |jt, args, class, _, _|
                jt.transfer(args, class, true, |fd, at, len, _| unsafe { libc::read(fd, at, len) }).map(Slot::int),
            (FILE_DISPATCHER | SOCKET_DISPATCHER, "readv0") => |jt, args, class, _, _|
                jt.transfer(args, class, true, |fd, at, len, _| unsafe { libc::readv(fd, at.cast(), len as i32) }).map(|n| Slot::long(n as i64)),
            (FILE_DISPATCHER, "pread0") => |jt, args, class, _, _|
                jt.transfer(args, class, true, |fd, at, len, position| unsafe { libc::pread(fd, at, len, position) }).map(Slot::int),
            (FILE_DISPATCHER | SOCKET_DISPATCHER, "write0") => |jt, args, class, _, _|
                jt.transfer(args, class, false, |fd, at, len, _| unsafe { libc::write(fd, at, len) }).map(Slot::int),
            (FILE_DISPATCHER | SOCKET_DISPATCHER, "writev0") => |jt, args, class, _, _|
                jt.transfer(args, class, false, |fd, at, len, _| unsafe { libc::writev(fd, at.cast(), len as i32) }).map(|n| Slot::long(n as i64)),
            (FILE_DISPATCHER, "pwrite0") => |jt, args, class, _, _|
                jt.transfer(args, class, false, |fd, at, len, position| unsafe { libc::pwrite(fd, at, len, position) }).map(Slot::int),
            (DATAGRAM_DISPATCHER, "read0") => |jt, args, class, _, _|
                jt.transfer(args, class, true, |fd, at, len, _| unsafe { libc::recv(fd, at, len, 0) }).map(Slot::int),
            (DATAGRAM_DISPATCHER, "readv0") => |jt, args, class, _, _|
                jt.transfer(args, class, true, |fd, at, len, _| unsafe { libc::recvmsg(fd, &mut message(at, len), 0) }).map(|n| Slot::long(n as i64)),
            (DATAGRAM_DISPATCHER, "write0") => |jt, args, class, _, _|
                jt.transfer(args, class, false, |fd, at, len, _| unsafe { libc::send(fd, at, len, 0) }).map(Slot::int),
            (DATAGRAM_DISPATCHER, "writev0") => |jt, args, class, _, _|
                jt.transfer(args, class, false, |fd, at, len, _| unsafe { libc::sendmsg(fd, &message(at, len), 0) }).map(|n| Slot::long(n as i64)),
            (DATAGRAM_DISPATCHER, "dup0") => |jt, args, _, _, _| {
                let (from, to) = (jt.fd(args, 0)?, jt.fd(args, 1)?);
                if unsafe { libc::dup2(from, to) } < 0 { return Err(jt.io_exception(errno(), "dup2 failed")); }
                Ok(Slot::NONE)
            },
            (FILE_DISPATCHER, "map0") => |jt, args, _, _, _| jt.map_file(args),
            (FILE_DISPATCHER, "unmap0") => |jt, args, _, _, _| {
                let (address, len) = range(args, 0);
                // SAFETY: the class library unmaps what it mapped, once nothing uses it.
                if unsafe { libc::munmap(address, len) } == 0 { return Ok(Slot::int(0)); }
                match errno() {
                    libc::EINTR => Ok(Slot::int(IOS_INTERRUPTED)),
                    errno => Err(jt.io_exception(errno, "Unmap failed")),
                }
            },
            (FILE_DISPATCHER, "isOther0") => |jt, args, _, _, _| {
                let fd = vm!(jt, heap).get_obj_view(args.params[0].as_ref())?.get_field("fd")?.as_int();
                // SAFETY: fstat fills it in when it returns 0.
                let mut stat: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe { libc::fstat(fd, &raw mut stat) } != 0 { return Err(jt.io_exception(errno(), "isOther0 failed")); }
                Ok(Slot::int(!matches!(stat.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFDIR | libc::S_IFLNK) as i32))
            },
            _ => return None,
        })
    }

    fn map_file(&mut self, args: &NativeArgs) -> Result<Slot> {
        let fd = vm!(self, heap).get_obj_view(args.params[0].as_ref())?.get_field("fd")?.as_int();
        let (position, len) = (args.params[2].as_long(), args.params[3].as_long() as usize);
        let sync = args.params[4].as_int() != 0;
        #[allow(unused_mut)]
        let (protection, mut flags) = match args.params[1].as_int() {
            MAP_RO => (libc::PROT_READ, libc::MAP_SHARED),
            MAP_RW => (libc::PROT_WRITE | libc::PROT_READ, libc::MAP_SHARED),
            MAP_PV => (libc::PROT_WRITE | libc::PROT_READ, libc::MAP_PRIVATE),
            _ => (0, 0),
        };
        if sync {
            #[cfg(target_os = "linux")]
            { flags |= libc::MAP_SYNC | libc::MAP_SHARED_VALIDATE; }
            #[cfg(not(target_os = "linux"))]
            return Err(self.alloc_exception_msg("java/lang/InternalError", "should never call map on platform where MAP_SYNC is unimplemented").into());
        }
        // SAFETY: a new mapping, where the system has room for it.
        let address = unsafe { libc::mmap(std::ptr::null_mut(), len, protection, flags, fd, position as libc::off_t) };
        if address != libc::MAP_FAILED {
            vm!(self, nativememory).register(address as u64, len as u64);
            return Ok(Slot::long(address as i64));
        }
        match errno() {
            errno if sync && errno == libc::ENOTSUP => Err(self.io_exception(errno, "map with mode MAP_SYNC unsupported")),
            libc::ENOMEM => Err(self.alloc_exception_msg("java/lang/OutOfMemoryError", "Map failed").into()),
            libc::EINTR => Ok(Slot::long(IOS_INTERRUPTED as i64)),
            errno => Err(self.io_exception(errno, "Map failed")),
        }
    }

    /// JNU_ThrowIOExceptionWithMessageAndLastError
    /// A system call that reads or writes, and convertReturnVal for its result.
    fn transfer(&mut self, args: &NativeArgs, class: &str, reads: bool, call: fn(i32, *mut libc::c_void, usize, libc::off_t) -> isize) -> Result<i32> {
        let fd = vm!(self, heap).get_obj_view(args.params[0].as_ref())?.get_field("fd")?.as_int();
        let (address, len) = (args.params[1].as_long() as *mut libc::c_void, args.params[2].as_int() as usize);
        let position = args.params.get(3).map_or(0, |position| position.as_long());
        let n = self.blocking_native(true, || call(fd, address, len, position));
        if n > 0 { return Ok(n as i32); }
        if n == 0 { return Ok(if reads { IOS_EOF } else { 0 }); }
        match errno() {
            libc::EAGAIN => Ok(IOS_UNAVAILABLE),
            libc::EINTR => Ok(IOS_INTERRUPTED),
            libc::ECONNRESET | libc::EPIPE if reads && class == SOCKET_DISPATCHER =>
                Err(self.alloc_exception_msg("sun/net/ConnectionResetException", "Connection reset").into()),
            libc::ECONNREFUSED if class == DATAGRAM_DISPATCHER => Err(self.alloc_exception("java/net/PortUnreachableException").into()),
            errno => Err(self.io_exception(errno, if reads { "Read failed" } else { "Write failed" })),
        }
    }

    pub(crate) fn io_exception_with_message(&mut self, errno: i32, message: &str) -> color_eyre::Report {
        let message = if errno == 0 { message.to_string() } else { format!("{} ({message})", error_string(errno)) };
        self.alloc_exception_msg("java/io/IOException", &message).into()
    }
}
