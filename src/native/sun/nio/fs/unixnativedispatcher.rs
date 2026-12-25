//! UnixNativeDispatcher.c: the file system, for java.nio.file

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

use color_eyre::eyre::Result;

use crate::native::java::io::io_util::restartable;
use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{errno, errno_for_java, errno_from_java, error_string, ju4, set_errno};

const SUPPORTS_OPENAT: i32 = 1 << 1;
#[cfg(target_os = "linux")]
const SUPPORTS_XATTR: i32 = 1 << 3;
#[cfg(target_os = "linux")]
const SUPPORTS_BIRTHTIME: i32 = 1 << 16;

/// ENT_BUF_SIZE
const ENTRY_SIZE: usize = 1024;

/// The fields of UnixFileAttributes. Times are seconds and nanoseconds.
struct Attributes {
    mode: u32,
    inode: u64,
    device: u64,
    /// For a special file: what it stands for.
    device_of_file: u64,
    links: u32,
    owner: u32,
    group: u32,
    size: i64,
    accessed: (i64, i64),
    modified: (i64, i64),
    changed: (i64, i64),
    /// If the file system knows.
    created: Option<(i64, i64)>,
}

impl Attributes {
    /// statx_wrapper and copy_statx_attributes
    #[cfg(target_os = "linux")]
    fn of(fd: c_int, path: *const c_char, flags: c_int) -> Option<Attributes> {
        // SAFETY: made of integers, which statx fills; the path is a string of the caller.
        let (result, found) = unsafe {
            let mut found: libc::statx = std::mem::zeroed();
            let mask = libc::STATX_BASIC_STATS | libc::STATX_BTIME;
            (restartable(|| libc::statx(fd, path, flags | libc::AT_STATX_SYNC_AS_STAT, mask, &mut found) as isize), found)
        };
        if result == -1 { return None; }
        let time = |t: libc::statx_timestamp| (t.tv_sec, t.tv_nsec.into());
        Some(Attributes {
            mode: found.stx_mode.into(),
            inode: found.stx_ino,
            device: libc::makedev(found.stx_dev_major, found.stx_dev_minor),
            device_of_file: libc::makedev(found.stx_rdev_major, found.stx_rdev_minor),
            links: found.stx_nlink,
            owner: found.stx_uid,
            group: found.stx_gid,
            size: found.stx_size as i64,
            accessed: time(found.stx_atime),
            modified: time(found.stx_mtime),
            changed: time(found.stx_ctime),
            created: (found.stx_mask & libc::STATX_BTIME != 0).then(|| time(found.stx_btime)),
        })
    }

    /// copy_stat_attributes
    #[cfg(not(target_os = "linux"))]
    #[allow(clippy::unnecessary_cast)] // the types differ between systems
    fn of(fd: c_int, path: *const c_char, flags: c_int) -> Option<Attributes> {
        // SAFETY: made of integers, which stat fills; the path is a string of the caller.
        let (result, found) = unsafe {
            let mut found: libc::stat = std::mem::zeroed();
            let is_open_file = *path == 0;
            (restartable(|| if is_open_file { libc::fstat(fd, &mut found) } else { libc::fstatat(fd, path, &mut found, flags) } as isize), found)
        };
        if result == -1 { return None; }
        Some(Attributes {
            mode: found.st_mode as u32,
            inode: found.st_ino as u64,
            device: found.st_dev as u64,
            device_of_file: found.st_rdev as u64,
            links: found.st_nlink as u32,
            owner: found.st_uid,
            group: found.st_gid,
            size: found.st_size as i64,
            accessed: (found.st_atime as i64, found.st_atime_nsec as i64),
            modified: (found.st_mtime as i64, found.st_mtime_nsec as i64),
            changed: (found.st_ctime as i64, found.st_ctime_nsec as i64),
            created: None,
        })
    }

    /// Of an open file.
    fn of_open(fd: c_int) -> Option<Attributes> {
        #[cfg(target_os = "linux")]
        const FLAGS: c_int = libc::AT_EMPTY_PATH;
        #[cfg(not(target_os = "linux"))]
        const FLAGS: c_int = 0;
        Self::of(fd, c"".as_ptr(), FLAGS)
    }
}

fn path(args: &NativeArgs, i: usize) -> *const c_char { args.params[i].as_long() as *const c_char }

/// The two times of a file, which Java has in nanoseconds.
fn times(args: &NativeArgs, first: usize) -> [libc::timespec; 2] {
    [first, first + 1].map(|i| {
        let time = args.params[i].as_long();
        libc::timespec { tv_sec: (time / 1_000_000_000) as _, tv_nsec: (time % 1_000_000_000) as _ }
    })
}

/// An entry of the users or groups with getpwuid_r and the like. `look_up` has a buffer and its
/// size, and `use_found` what it found. None: there is none, see errno.
fn entry<E, T>(size: c_int, look_up: impl Fn(&mut E, *mut c_char, usize, *mut *mut E) -> c_int, use_found: impl Fn(&E) -> Option<T>) -> Option<T> {
    // SAFETY: no arguments besides a name.
    let mut size = usize::try_from(unsafe { libc::sysconf(size) }).unwrap_or(ENTRY_SIZE);
    loop {
        let mut buffer = vec![0 as c_char; size];
        // SAFETY: passwd and group are made of integers and pointers.
        let mut found: E = unsafe { std::mem::zeroed() };
        let mut result = null_mut();
        set_errno(0);
        let error = restartable(|| look_up(&mut found, buffer.as_mut_ptr(), size, &mut result) as isize) as c_int;
        if error == libc::EINTR { continue; }
        if error == 0 && !result.is_null() {
            if let Some(value) = use_found(&found) { return Some(value); }
        }
        // These functions return the error, which most systems leave in errno, too.
        if error > 0 { set_errno(error); }
        if errno() != libc::ERANGE { return None; }
        size += ENTRY_SIZE;
    }
}

/// The bytes of a name that isn't empty.
///
/// SAFETY: null, or a string.
unsafe fn name(at: *const c_char) -> Option<Vec<u8>> {
    if at.is_null() { return None; }
    Some(unsafe { CStr::from_ptr(at) }.to_bytes().to_vec()).filter(|name| !name.is_empty())
}

fn user<T>(look_up: impl Fn(&mut libc::passwd, *mut c_char, usize, *mut *mut libc::passwd) -> c_int, value: impl Fn(&libc::passwd) -> T) -> Option<T> {
    // SAFETY: the entry that was found has strings.
    entry(libc::_SC_GETPW_R_SIZE_MAX, look_up, |found| unsafe { name(found.pw_name) }.map(|_| value(found)))
}
fn group<T>(look_up: impl Fn(&mut libc::group, *mut c_char, usize, *mut *mut libc::group) -> c_int, value: impl Fn(&libc::group) -> T) -> Option<T> {
    // SAFETY: as above.
    entry(libc::_SC_GETGR_R_SIZE_MAX, look_up, |found| unsafe { name(found.gr_name) }.map(|_| value(found)))
}

// SAFETY, for all calls of C functions here: descriptors can be wrong, and then the function
// says so; the class library has made the strings and buffers, and keeps them for the call.
impl JavaThread {
    pub(crate) fn lookup_unix_native_dispatcher(name: &str) -> Option<NativeFn> {
        Some(match name {
            "init" => |_, _, _, _, _| Ok(Slot::int(Self::file_system_capabilities())),
            "fchmodatNoFollowSupported0" => |_, _, _, _, _| Ok(Slot::int(!cfg!(any(target_os = "linux", target_family = "wasm")) as i32)),

            "getcwd" => |jt, _, _, _, _| {
                let mut buffer = [0 as c_char; libc::PATH_MAX as usize + 1];
                if unsafe { libc::getcwd(buffer.as_mut_ptr(), buffer.len()) }.is_null() { return jt.throw_unix(errno()); }
                Ok(jt.bytes_of(buffer.as_ptr()))
            },
            "realpath0" => |jt, args, _, _, _| {
                let path = path(args, 0);
                let mut buffer = [0 as c_char; libc::PATH_MAX as usize + 1];
                if jt.blocking_native(false, || unsafe { libc::realpath(path, buffer.as_mut_ptr()) }.is_null()) { return jt.throw_unix(errno()); }
                Ok(jt.bytes_of(buffer.as_ptr()))
            },
            "readlink0" => |jt, args, _, _, _| {
                let path = path(args, 0);
                let mut buffer = [0u8; libc::PATH_MAX as usize + 1];
                let len = unsafe { libc::readlink(path, buffer.as_mut_ptr().cast(), buffer.len()) };
                if len == -1 { return jt.throw_unix(errno()); }
                if len as usize == buffer.len() { return jt.throw_unix(libc::ENAMETOOLONG); }
                Ok(Slot::obj_ref(vm!(jt, heap).alloc_byte_array(&buffer[..len as usize])))
            },
            "strerror" => |jt, args, _, _, _| {
                let text = error_string(errno_from_java(args.params[0].as_int()));
                Ok(Slot::obj_ref(vm!(jt, heap).alloc_byte_array(text.as_bytes())))
            },

            "open0" => |jt, args, _, _, _| {
                let (path, flags, mode) = (path(args, 0), args.params[1].as_int(), args.params[2].as_int());
                jt.unix_call(true, || unsafe { libc::open(path, flags, mode) } as isize)
            },
            "openat0" => |jt, args, _, _, _| {
                let (fd, path, flags, mode) = (args.params[0].as_int(), path(args, 1), args.params[2].as_int(), args.params[3].as_int());
                jt.unix_call(true, || unsafe { libc::openat(fd, path, flags, mode) } as isize)
            },
            "dup" => |jt, args, _, _, _| {
                let fd = args.params[0].as_int();
                jt.unix_call(false, || unsafe { libc::dup(fd) } as isize)
            },
            "close0" => |jt, args, _, _, _| {
                let fd = args.params[0].as_int();
                // After EINTR it is closed, too.
                if jt.blocking_native(true, || unsafe { libc::close(fd) }) == -1 && errno() != libc::EINTR { return jt.throw_unix(errno()); }
                Ok(Slot::NONE)
            },
            "read0" => |jt, args, _, _, _| {
                let (fd, buffer, len) = (args.params[0].as_int(), args.params[1].as_long() as *mut c_void, args.params[2].as_int());
                jt.unix_call(true, || unsafe { libc::read(fd, buffer, len as usize) })
            },
            "write0" => |jt, args, _, _, _| {
                let (fd, buffer, len) = (args.params[0].as_int(), args.params[1].as_long() as *const c_void, args.params[2].as_int());
                jt.unix_call(true, || unsafe { libc::write(fd, buffer, len as usize) })
            },

            "opendir0" => |jt, args, _, _, _| {
                let path = path(args, 0);
                let directory = jt.blocking_native(false, || unsafe { libc::opendir(path) });
                if directory.is_null() { jt.throw_unix(errno()) } else { Ok(Slot::long(directory as i64)) }
            },
            "fdopendir" => |jt, args, _, _, _| {
                let directory = unsafe { libc::fdopendir(args.params[0].as_int()) };
                if directory.is_null() { jt.throw_unix(errno()) } else { Ok(Slot::long(directory as i64)) }
            },
            "closedir" => |jt, args, _, _, _| {
                let directory = args.params[0].as_long() as *mut libc::DIR;
                if unsafe { libc::closedir(directory) } == -1 && errno() != libc::EINTR { return jt.throw_unix(errno()); }
                Ok(Slot::NONE)
            },
            "readdir0" => |jt, args, _, _, _| {
                let directory = args.params[0].as_long() as *mut libc::DIR;
                let entry = jt.blocking_native(false, || { set_errno(0); unsafe { libc::readdir(directory) } });
                if entry.is_null() { return if errno() == 0 { Ok(Slot::NULL) } else { jt.throw_unix(errno()) }; }
                Ok(jt.bytes_of(unsafe { &raw const (*entry).d_name }.cast()))
            },

            "stat0" => |jt, args, _, _, _| {
                let path = path(args, 0);
                match Attributes::of(libc::AT_FDCWD, path, 0) {
                    Some(attributes) => { jt.copy_attributes(&attributes, args.params[1].as_ref())?; Ok(Slot::int(0)) }
                    None => Ok(Slot::int(errno_for_java(errno()))),
                }
            },
            "lstat0" => |jt, args, _, _, _| jt.store_attributes(Attributes::of(libc::AT_FDCWD, path(args, 0), libc::AT_SYMLINK_NOFOLLOW), args.params[1]),
            "fstat0" => |jt, args, _, _, _| jt.store_attributes(Attributes::of_open(args.params[0].as_int()), args.params[1]),
            "fstatat0" => |jt, args, _, _, _| {
                let flags = args.params[2].as_int() & libc::AT_SYMLINK_NOFOLLOW;
                jt.store_attributes(Attributes::of(args.params[0].as_int(), path(args, 1), flags), args.params[3])
            },
            "access0" => |_, args, _, _, _| {
                let (path, mode) = (path(args, 0), args.params[1].as_int());
                let failed = restartable(|| unsafe { libc::access(path, mode) } as isize) == -1;
                Ok(Slot::int(if failed { errno_for_java(errno()) } else { 0 }))
            },
            "statvfs0" => |jt, args, _, _, _| jt.file_store_attributes(args),

            "mknod0" => |jt, args, _, _, _| {
                let (path, mode, device) = (path(args, 0), args.params[1].as_int(), args.params[2].as_long());
                jt.unix_command(|| unsafe { libc::mknod(path, mode as libc::mode_t, device as libc::dev_t) })
            },
            "mkdir0" => |jt, args, _, _, _| {
                let (path, mode) = (path(args, 0), args.params[1].as_int());
                jt.unix_command(|| unsafe { libc::mkdir(path, mode as libc::mode_t) })
            },
            "rmdir0" => |jt, args, _, _, _| { let path = path(args, 0); jt.unix_command(|| unsafe { libc::rmdir(path) }) },
            "link0" => |jt, args, _, _, _| { let (from, to) = (path(args, 0), path(args, 1)); jt.unix_command(|| unsafe { libc::link(from, to) }) },
            "symlink0" => |jt, args, _, _, _| { let (from, to) = (path(args, 0), path(args, 1)); jt.unix_command(|| unsafe { libc::symlink(from, to) }) },
            "unlink0" => |jt, args, _, _, _| { let path = path(args, 0); jt.unix_command(|| unsafe { libc::unlink(path) }) },
            "unlinkat0" => |jt, args, _, _, _| {
                let (fd, path, flags) = (args.params[0].as_int(), path(args, 1), args.params[2].as_int());
                jt.unix_command(|| unsafe { libc::unlinkat(fd, path, flags) })
            },
            "rename0" => |jt, args, _, _, _| { let (from, to) = (path(args, 0), path(args, 1)); jt.unix_command(|| unsafe { libc::rename(from, to) }) },
            "renameat0" => |jt, args, _, _, _| {
                let (from_fd, from, to_fd, to) = (args.params[0].as_int(), path(args, 1), args.params[2].as_int(), path(args, 3));
                jt.unix_command(|| unsafe { libc::renameat(from_fd, from, to_fd, to) })
            },

            "chown0" => |jt, args, _, _, _| {
                let (path, owner, group) = (path(args, 0), args.params[1].as_int() as u32, args.params[2].as_int() as u32);
                jt.unix_command(|| unsafe { libc::chown(path, owner, group) })
            },
            "lchown0" => |jt, args, _, _, _| {
                let (path, owner, group) = (path(args, 0), args.params[1].as_int() as u32, args.params[2].as_int() as u32);
                jt.unix_command(|| unsafe { libc::lchown(path, owner, group) })
            },
            "fchown0" => |jt, args, _, _, _| {
                let (fd, owner, group) = (args.params[0].as_int(), args.params[1].as_int() as u32, args.params[2].as_int() as u32);
                jt.unix_command(|| unsafe { libc::fchown(fd, owner, group) })
            },
            "chmod0" => |jt, args, _, _, _| {
                let (path, mode) = (path(args, 0), args.params[1].as_int());
                jt.unix_command(|| unsafe { libc::chmod(path, mode as libc::mode_t) })
            },
            "fchmod0" => |jt, args, _, _, _| {
                let (fd, mode) = (args.params[0].as_int(), args.params[1].as_int());
                jt.unix_command(|| unsafe { libc::fchmod(fd, mode as libc::mode_t) })
            },
            "fchmodat0" => |jt, args, _, _, _| {
                let (fd, path, mode, flags) = (args.params[0].as_int(), path(args, 1), args.params[2].as_int(), args.params[3].as_int());
                jt.unix_command(|| unsafe { libc::fchmodat(fd, path, mode as libc::mode_t, flags) })
            },
            "futimens0" => |jt, args, _, _, _| {
                let (fd, times) = (args.params[0].as_int(), times(args, 1));
                jt.unix_command(|| unsafe { libc::futimens(fd, times.as_ptr()) })
            },
            "utimensat0" => |jt, args, _, _, _| {
                let (fd, path, times, flags) = (args.params[0].as_int(), path(args, 1), times(args, 2), args.params[4].as_int());
                jt.unix_command(|| unsafe { libc::utimensat(fd, path, times.as_ptr(), flags) })
            },

            "getpwuid" => |jt, args, _, _, _| {
                let id = args.params[0].as_int() as libc::uid_t;
                let found = user(|e, at, len, to| unsafe { libc::getpwuid_r(id, e, at, len, to) }, |e| unsafe { self::name(e.pw_name) });
                jt.name_or_error(found.flatten())
            },
            "getgrgid" => |jt, args, _, _, _| {
                let id = args.params[0].as_int() as libc::gid_t;
                let found = group(|e, at, len, to| unsafe { libc::getgrgid_r(id, e, at, len, to) }, |e| unsafe { self::name(e.gr_name) });
                jt.name_or_error(found.flatten())
            },
            "getpwnam0" => |jt, args, _, _, _| {
                let name = path(args, 0);
                jt.id_or_error(user(|e, at, len, to| unsafe { libc::getpwnam_r(name, e, at, len, to) }, |e| e.pw_uid))
            },
            "getgrnam0" => |jt, args, _, _, _| {
                let name = path(args, 0);
                jt.id_or_error(group(|e, at, len, to| unsafe { libc::getgrnam_r(name, e, at, len, to) }, |e| e.gr_gid))
            },

            #[cfg(target_os = "linux")]
            "fgetxattr0" => |jt, args, _, _, _| {
                let (fd, name, value, len) = (args.params[0].as_int(), path(args, 1), args.params[2].as_long() as *mut c_void, args.params[3].as_int());
                jt.attribute_call(|| unsafe { libc::fgetxattr(fd, name, value, len as usize) })
            },
            #[cfg(target_os = "linux")]
            "fsetxattr0" => |jt, args, _, _, _| {
                let (fd, name, value, len) = (args.params[0].as_int(), path(args, 1), args.params[2].as_long() as *const c_void, args.params[3].as_int());
                jt.attribute_call(|| unsafe { libc::fsetxattr(fd, name, value, len as usize, 0) } as isize)
            },
            #[cfg(target_os = "linux")]
            "fremovexattr0" => |jt, args, _, _, _| {
                let (fd, name) = (args.params[0].as_int(), path(args, 1));
                jt.attribute_call(|| unsafe { libc::fremovexattr(fd, name) } as isize)
            },
            #[cfg(target_os = "linux")]
            "flistxattr" => |jt, args, _, _, _| {
                let (fd, list, len) = (args.params[0].as_int(), args.params[1].as_long() as *mut c_char, args.params[2].as_int());
                jt.attribute_call(|| unsafe { libc::flistxattr(fd, list, len as usize) })
            },
            _ => return None,
        })
    }

    #[cfg(target_os = "linux")]
    fn file_system_capabilities() -> i32 { SUPPORTS_OPENAT | SUPPORTS_BIRTHTIME | SUPPORTS_XATTR }
    #[cfg(not(target_os = "linux"))]
    fn file_system_capabilities() -> i32 { SUPPORTS_OPENAT }

    /// A call that may be interrupted, and its result, or a UnixException.
    fn unix_call(&mut self, blocks: bool, call: impl FnMut() -> isize) -> Result<Slot> {
        let result = self.blocking_native(blocks, || restartable(call));
        if result == -1 { self.throw_unix(errno()) } else { Ok(Slot::int(result as i32)) }
    }

    /// The same for one without a result.
    fn unix_command(&mut self, mut call: impl FnMut() -> c_int) -> Result<Slot> {
        self.unix_call(false, || call() as isize).map(|_| Slot::NONE)
    }

    /// For extended attributes, which HotSpot doesn't try again.
    #[cfg(target_os = "linux")]
    fn attribute_call(&mut self, call: impl FnOnce() -> isize) -> Result<Slot> {
        let result = self.blocking_native(false, call);
        if result == -1 { self.throw_unix(errno()) } else { Ok(Slot::int(result as i32)) }
    }

    /// A byte[] with a string.
    fn bytes_of(&mut self, string: *const c_char) -> Slot {
        // SAFETY: the callers have it from a C function.
        Slot::obj_ref(vm!(self, heap).alloc_byte_array(unsafe { CStr::from_ptr(string) }.to_bytes()))
    }

    fn name_or_error(&mut self, name: Option<Vec<u8>>) -> Result<Slot> {
        match name {
            Some(name) => Ok(Slot::obj_ref(vm!(self, heap).alloc_byte_array(&name))),
            None => self.throw_unix(if errno() == 0 { libc::ENOENT } else { errno() }),
        }
    }

    /// -1 for a name that there isn't.
    fn id_or_error(&mut self, id: Option<u32>) -> Result<Slot> {
        match (id, errno()) {
            (Some(id), _) => Ok(Slot::int(id as i32)),
            (None, 0 | libc::ENOENT | libc::ESRCH | libc::EBADF | libc::EPERM) => Ok(Slot::int(-1)),
            (None, error) => self.throw_unix(error),
        }
    }

    fn store_attributes(&mut self, attributes: Option<Attributes>, object: Slot) -> Result<Slot> {
        let Some(attributes) = attributes else { return self.throw_unix(errno()) };
        self.copy_attributes(&attributes, object.as_ref())?;
        Ok(Slot::NONE)
    }

    fn copy_attributes(&mut self, from: &Attributes, object: ju4) -> Result<()> {
        let to = vm!(self, heap).get_obj_view(object)?;
        for (field, value) in [("st_mode", from.mode), ("st_nlink", from.links), ("st_uid", from.owner), ("st_gid", from.group)] {
            to.put_field(field, Slot::int(value as i32))?;
        }
        for (field, value) in [
            ("st_ino", from.inode as i64), ("st_dev", from.device as i64), ("st_rdev", from.device_of_file as i64), ("st_size", from.size),
            ("st_atime_sec", from.accessed.0), ("st_atime_nsec", from.accessed.1),
            ("st_mtime_sec", from.modified.0), ("st_mtime_nsec", from.modified.1),
            ("st_ctime_sec", from.changed.0), ("st_ctime_nsec", from.changed.1),
        ] { to.put_field(field, Slot::long(value))?; }
        to.put_field("birthtime_available", Slot::int(from.created.is_some() as i32))?;
        if let Some((seconds, nanos)) = from.created {
            to.put_field("st_birthtime_sec", Slot::long(seconds))?;
            to.put_field("st_birthtime_nsec", Slot::long(nanos))?;
        }
        Ok(())
    }

    /// `statvfs0`
    #[allow(clippy::unnecessary_cast)] // the types differ between systems
    fn file_store_attributes(&mut self, args: &NativeArgs) -> Result<Slot> {
        let path = path(args, 0);
        // SAFETY: made of integers.
        let mut found: libc::statvfs = unsafe { std::mem::zeroed() };
        if restartable(|| unsafe { libc::statvfs(path, &mut found) } as isize) == -1 { return self.throw_unix(errno()); }
        let to = vm!(self, heap).get_obj_view(args.params[1].as_ref())?;
        for (field, value) in [("f_frsize", found.f_frsize as i64), ("f_blocks", found.f_blocks as i64), ("f_bfree", found.f_bfree as i64), ("f_bavail", found.f_bavail as i64)] {
            to.put_field(field, Slot::long(value))?;
        }
        Ok(Slot::NONE)
    }
}
