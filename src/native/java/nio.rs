//! Files in memory: map0 and unmap0 of libnio's UnixFileDispatcherImpl.c, and MappedMemoryUtils.c.

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{error_string, errno};

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const FILE_DISPATCHER: &str = "sun/nio/ch/UnixFileDispatcherImpl";
const MAPPED_MEMORY: &str = "java/nio/MappedMemoryUtils";

/// The modes of UnixFileDispatcherImpl.
const MAP_RO: i32 = 0;
const MAP_RW: i32 = 1;
const MAP_PV: i32 = 2;

const IOS_INTERRUPTED: i32 = -3;

/// The address and length in two parameters.
fn range(args: &NativeArgs, first: usize) -> (*mut libc::c_void, usize) {
    (args.params[first].as_long() as *mut libc::c_void, args.params[first + 1].as_long() as usize)
}

impl JavaThread {
    pub(crate) fn lookup_mapped_memory(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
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
            (MAPPED_MEMORY, "isLoaded0") => |jt, args, _, _, _| {
                let (address, len) = range(args, 0);
                let mut pages = vec![0u8; args.params[2].as_long() as usize];
                // SAFETY: there is a byte for each page of the range.
                if unsafe { libc::mincore(address, len, pages.as_mut_ptr().cast()) } == -1 {
                    return Err(jt.io_exception(errno(), "mincore failed"));
                }
                Ok(Slot::int(pages.iter().all(|&page| page != 0) as i32))
            },
            (MAPPED_MEMORY, "load0") => |jt, args, _, _, _| jt.advise(args, libc::MADV_WILLNEED, "madvise with advise MADV_WILLNEED failed"),
            (MAPPED_MEMORY, "unload0") => |jt, args, _, _, _| jt.advise(args, libc::MADV_DONTNEED, "madvise with advise MADV_DONTNEED failed"),
            (MAPPED_MEMORY, "force0") => |jt, args, _, _, _| {
                let (address, len) = range(args, 1);
                // SAFETY: only writes what is mapped to its file.
                let result = jt.blocking_native(true, || match unsafe { libc::msync(address, len, libc::MS_SYNC) } {
                    0 => Ok(()),
                    _ => Err(errno()),
                });
                result.map(|()| Slot::NONE).map_err(|errno| jt.io_exception_with_message(errno, "msync with parameter MS_SYNC failed"))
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

    fn advise(&mut self, args: &NativeArgs, advice: i32, message: &str) -> Result<Slot> {
        let (address, len) = range(args, 0);
        // SAFETY: what is mapped keeps its contents, as they are in the file.
        if unsafe { libc::madvise(address, len, advice) } == 0 { return Ok(Slot::NONE); }
        Err(self.io_exception_with_message(errno(), message))
    }

    /// JNU_ThrowIOExceptionWithMessageAndLastError
    fn io_exception_with_message(&mut self, errno: i32, message: &str) -> color_eyre::Report {
        let message = if errno == 0 { message.to_string() } else { format!("{} ({message})", error_string(errno)) };
        self.alloc_exception_msg("java/io/IOException", &message).into()
    }
}
