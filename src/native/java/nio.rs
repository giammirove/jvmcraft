//! Mapped files: libnio's MappedMemoryUtils.c.

use color_eyre::eyre::Result;

use crate::native::native_args::NativeArgs;
use crate::native::sun::nio::ch::dispatcher::range;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::utils::errno;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;

const MAPPED_MEMORY: &str = "java/nio/MappedMemoryUtils";

impl JavaThread {
    pub(crate) fn lookup_mapped_memory(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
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

    fn advise(&mut self, args: &NativeArgs, advice: i32, message: &str) -> Result<Slot> {
        let (address, len) = range(args, 0);
        // SAFETY: what is mapped keeps its contents, as they are in the file.
        if unsafe { libc::madvise(address, len, advice) } == 0 { return Ok(Slot::NONE); }
        Err(self.io_exception_with_message(errno(), message))
    }
}
