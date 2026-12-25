//! LinuxNativeDispatcher.c

use std::ffi::{c_char, CStr};

use color_eyre::eyre::Result;

#[cfg(target_os = "linux")]
use libc::{endmntent, getmntent_r, mntent, setmntent};

use crate::native::java::io::io_util::restartable;
use crate::native::native_args::NativeArgs;
use crate::native::sun::nio::ch::{IOS_UNAVAILABLE, IOS_UNSUPPORTED_CASE};
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{errno, errno_for_java};
#[cfg(target_os = "emscripten")]
use crate::utils::set_errno;

/// mntent.h, which the crate `libc` doesn't have for Emscripten.
#[cfg(target_os = "emscripten")]
mod declarations {
    use std::ffi::{c_char, c_int};

    #[repr(C)]
    #[allow(non_camel_case_types)]
    pub struct mntent {
        pub mnt_fsname: *mut c_char,
        pub mnt_dir: *mut c_char,
        pub mnt_type: *mut c_char,
        pub mnt_opts: *mut c_char,
        mnt_freq: c_int,
        mnt_passno: c_int,
    }

    unsafe extern "C" {
        pub fn setmntent(path: *const c_char, mode: *const c_char) -> *mut libc::FILE;
        pub fn getmntent_r(file: *mut libc::FILE, entry: *mut mntent, buffer: *mut c_char, len: c_int) -> *mut mntent;
        pub fn endmntent(file: *mut libc::FILE) -> c_int;
    }
}
#[cfg(target_os = "emscripten")]
use declarations::*;

impl JavaThread {
    /// `setmntent0(JJ)J`
    pub(crate) fn nat_linux_native_dispatcher_setmntent0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (path, mode) = (args.params[0].as_long() as *const c_char, args.params[1].as_long() as *const c_char);
        loop {
            // SAFETY: both are strings of the class library.
            let file = unsafe { setmntent(path, mode) };
            if !file.is_null() { return Ok(Slot::long(file as i64)); }
            if errno() != libc::EINTR { return self.throw_unix(errno()); }
        }
    }

    /// `getmntent0(JLsun/nio/fs/UnixMountEntry;JI)I`
    pub(crate) fn nat_linux_native_dispatcher_getmntent0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (file, buffer) = (args.params[0].as_long() as *mut libc::FILE, args.params[2].as_long() as *mut c_char);
        // SAFETY: made of integers and pointers.
        let mut entry: mntent = unsafe { std::mem::zeroed() };
        // SAFETY: the file is from `setmntent0`, and the buffer has the length given.
        if unsafe { getmntent_r(file, &mut entry, buffer, args.params[3].as_int()) }.is_null() { return Ok(Slot::int(-1)); }
        for (field, text) in [("name", entry.mnt_fsname), ("dir", entry.mnt_dir), ("fstype", entry.mnt_type), ("opts", entry.mnt_opts)] {
            // SAFETY: strings in the buffer.
            let text = unsafe { CStr::from_ptr(text) }.to_bytes();
            let bytes = text.iter().map(|&b| Slot::int(b as i8 as i32)).collect();
            let array = vm!(self, heap).alloc_array("byte", bytes, text.len())?;
            vm!(self, heap).get_obj_view(args.params[1].as_ref())?.put_field(field, Slot::obj_ref(array))?;
        }
        Ok(Slot::int(0))
    }

    /// `endmntent(J)V`
    pub(crate) fn nat_linux_native_dispatcher_endmntent(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        // SAFETY: from `setmntent0`, and closed once.
        unsafe { endmntent(args.params[0].as_long() as *mut libc::FILE); }
        Ok(Slot::NONE)
    }

    /// `posix_fadvise(IJJI)I`
    pub(crate) fn nat_linux_native_dispatcher_posix_fadvise(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (fd, offset, len, advice) = (args.params[0].as_int(), args.params[1].as_long(), args.params[2].as_long(), args.params[3].as_int());
        // SAFETY: no memory is involved.
        Ok(Slot::int(errno_for_java(unsafe { libc::posix_fadvise(fd, offset, len, advice) })))
    }

    /// `directCopy0(IIJ)I`
    pub(crate) fn nat_linux_native_dispatcher_direct_copy0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (dst, src, cancel) = (args.params[0].as_int(), args.params[1].as_int(), args.params[2].as_long() as *const i32);
        // 1 MB gives cancellation a chance; else as much as the system copies in one call.
        let count = if cancel.is_null() { 0x7fff_f000 } else { 1 << 20 };
        // SAFETY: the class library keeps it until this returns; another thread sets it.
        let is_cancelled = || !cancel.is_null() && unsafe { cancel.read_volatile() } != 0;
        loop {
            match self.blocking_native(true, || copy_file_range(src, dst, count)) {
                0 => return Ok(Slot::int(0)),
                -1 => match errno() {
                    // sendfile then
                    libc::EINVAL | libc::ENOSYS | libc::EXDEV => break,
                    error => return Err(self.io_exception(error, "Copy failed")),
                },
                _ if is_cancelled() => return self.throw_unix(libc::ECANCELED),
                _ => {}
            }
        }
        loop {
            match self.blocking_native(true, || send_file(src, dst, count)) {
                0 => return Ok(Slot::int(0)),
                -1 => match errno() {
                    libc::EAGAIN => return Ok(Slot::int(IOS_UNAVAILABLE)),
                    libc::EINVAL | libc::ENOSYS => return Ok(Slot::int(IOS_UNSUPPORTED_CASE)),
                    error => return self.throw_unix(error),
                },
                _ if is_cancelled() => return self.throw_unix(libc::ECANCELED),
                _ => {}
            }
        }
    }

    /// `UnixFileSystem.bufferedCopy0(IIJIJ)V`: for what directCopy0 can't copy.
    pub(crate) fn nat_unix_file_system_buffered_copy0(&mut self, args: &NativeArgs, _: &str, _: &str, _: &str) -> Result<Slot> {
        let (dst, src, buffer) = (args.params[0].as_int(), args.params[1].as_int(), args.params[2].as_long() as *mut u8);
        let (size, cancel) = (args.params[3].as_int() as usize, args.params[4].as_long() as *const i32);
        loop {
            // SAFETY: the class library keeps the buffer of this size until this returns.
            let read = self.blocking_native(true, || restartable(|| unsafe { libc::read(src, buffer.cast(), size) }));
            if read < 0 { return self.throw_unix(errno()); }
            if read == 0 { return Ok(Slot::NONE); }
            // SAFETY: as in directCopy0.
            if !cancel.is_null() && unsafe { cancel.read_volatile() } != 0 { return self.throw_unix(libc::ECANCELED); }
            let (mut position, end) = (0, read as usize);
            while position < end {
                // SAFETY: what was read.
                let written = self.blocking_native(true, || restartable(|| unsafe { libc::write(dst, buffer.add(position).cast(), end - position) }));
                if written == -1 { return self.throw_unix(errno()); }
                position += written as usize;
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn copy_file_range(src: i32, dst: i32, count: usize) -> isize {
    // SAFETY: at the positions of the files.
    restartable(|| unsafe { libc::copy_file_range(src, std::ptr::null_mut(), dst, std::ptr::null_mut(), count, 0) })
}

#[cfg(target_os = "linux")]
fn send_file(src: i32, dst: i32, count: usize) -> isize {
    // SAFETY: at the position of the file.
    restartable(|| unsafe { libc::sendfile(dst, src, std::ptr::null_mut(), count) })
}

// Emscripten has neither.
#[cfg(target_os = "emscripten")]
fn copy_file_range(_: i32, _: i32, _: usize) -> isize { set_errno(libc::ENOSYS); -1 }
#[cfg(target_os = "emscripten")]
fn send_file(_: i32, _: i32, _: usize) -> isize { set_errno(libc::ENOSYS); -1 }
