//! FileDescriptor_md.c

use color_eyre::eyre::Result;

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::errno;

impl JavaThread {
    pub(crate) fn lookup_java_io_filedescriptor(name: &str) -> Option<NativeFn> {
        Some(match name {
            "initIDs" => |_, _, _, _, _| Ok(Slot::NONE),
            "getHandle" => |_, _, _, _, _| Ok(Slot::long(-1)),
            // SAFETY: fcntl refuses what isn't a descriptor.
            "getAppend" => |_, args, _, _, _| Ok(Slot::int((unsafe { libc::fcntl(args.params[0].as_int(), libc::F_GETFL) } & libc::O_APPEND != 0) as i32)),
            "close0" => |jt, args, _, _, _| jt.close_descriptor(args),
            "sync0" => |jt, args, _, _, _| jt.sync_descriptor(args),
            _ => return None,
        })
    }

    /// fileDescriptorClose
    fn close_descriptor(&mut self, args: &NativeArgs) -> Result<Slot> {
        let this = vm!(self, heap).get_obj_view(args.recv().as_ref())?;
        let fd = this.get_field("fd")?.as_int();
        if fd == -1 { return Ok(Slot::NONE); }
        // Before it is closed: another file may get the number.
        this.put_field("fd", Slot::int(-1))?;
        if (0..=2).contains(&fd) {
            let _scope = self.scratch_scope();
            let this = self.gc_root(args.recv().as_ref());
            // SAFETY: a constant path.
            let null = self.blocking_native(true, || unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY) });
            if null < 0 {
                let error = errno();
                vm!(self, heap).get_obj_view(this.get())?.put_field("fd", Slot::int(fd))?;
                return Err(self.io_exception(error, "open /dev/null failed"));
            }
            // SAFETY: both are open.
            self.blocking_native(true, || unsafe { libc::dup2(null, fd); libc::close(null); });
            return Ok(Slot::NONE);
        }
        self.close_fd(fd)
    }

    fn close_fd(&mut self, fd: i32) -> Result<Slot> {
        // SAFETY: the caller gives the descriptor up.
        if self.blocking_native(true, || unsafe { libc::close(fd) }) == -1 && errno() != libc::EINTR {
            return Err(self.io_exception(errno(), "close failed"));
        }
        Ok(Slot::NONE)
    }

    /// FileCleanable.cleanupClose0
    pub(crate) fn nat_file_cleanable_cleanup_close0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        match args.params[0].as_int() {
            -1 => Ok(Slot::NONE),
            fd => self.close_fd(fd),
        }
    }

    fn sync_descriptor(&mut self, args: &NativeArgs) -> Result<Slot> {
        let fd = vm!(self, heap).get_obj_view(args.recv().as_ref())?.get_field("fd")?.as_int();
        // SAFETY: fsync refuses what isn't a descriptor.
        if self.blocking_native(true, || unsafe { libc::fsync(fd) }) == -1 {
            return Err(self.alloc_exception_msg("java/io/SyncFailedException", "sync failed").into());
        }
        Ok(Slot::NONE)
    }
}
