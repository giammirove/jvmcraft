//! libjava's io_util.c: reading and writing for FileInputStream, FileOutputStream and
//! RandomAccessFile, all of which have their FileDescriptor in a field `fd`.

use color_eyre::eyre::Result;

use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;
use crate::utils::{errno, ju4};

impl JavaThread {
    /// getFD, with the exception for a closed one.
    fn io_fd(&mut self, stream: ju4) -> Result<i32> {
        let heap = vm!(self, heap);
        let descriptor = heap.get_obj_view(stream)?.get_field("fd")?.as_ref();
        let fd = if descriptor == 0 { -1 } else { heap.get_obj_view(descriptor)?.get_field("fd")?.as_int() };
        if fd == -1 { return Err(self.alloc_exception_msg("java/io/IOException", "Stream Closed").into()); }
        Ok(fd)
    }

    /// JNU_ThrowIOExceptionWithLastError
    pub(crate) fn io_exception(&mut self, errno: i32, default: &str) -> color_eyre::Report {
        let message = if errno == 0 { default.to_string() } else { crate::utils::error_string(errno) };
        self.alloc_exception_msg("java/io/IOException", &message).into()
    }

    /// The array and the part of it that a call is about, after the checks.
    fn io_range(&mut self, bytes: ju4, off: i32, len: i32) -> Result<std::ops::Range<usize>> {
        let array_len = vm!(self, heap).get_array_view(self.non_null_ref(bytes)?)?.len();
        if off < 0 || len < 0 || off as usize + len as usize > array_len {
            return Err(self.alloc_exception("java/lang/IndexOutOfBoundsException").into());
        }
        Ok(off as usize..off as usize + len as usize)
    }

    /// readSingle
    pub(crate) fn io_read_single(&mut self, stream: ju4) -> Result<Slot> {
        let fd = self.io_fd(stream)?;
        let mut byte = 0u8;
        let at = &raw mut byte;
        match self.blocking_native(true, || unsafe { restartable(|| libc::read(fd, at.cast(), 1)) }) {
            0 => Ok(Slot::int(-1)),
            -1 => Err(self.io_exception(errno(), "Read error")),
            _ => Ok(Slot::int(byte as i32)),
        }
    }

    /// readBytes
    pub(crate) fn io_read_bytes(&mut self, stream: ju4, bytes: ju4, off: i32, len: i32) -> Result<Slot> {
        let range = self.io_range(bytes, off, len)?;
        if range.is_empty() { return Ok(Slot::int(0)); }
        let fd = self.io_fd(stream)?;
        let mut buffer = vec![0u8; range.len()];
        let (at, bytes) = (buffer.as_mut_ptr(), self.gc_root(bytes));
        match self.blocking_native(true, || unsafe { restartable(|| libc::read(fd, at.cast(), buffer.len())) }) {
            0 => Ok(Slot::int(-1)),
            -1 => Err(self.io_exception(errno(), "Read error")),
            n => {
                let read = &buffer[..n as usize];
                vm!(self, heap).get_array_view(bytes.get())?.bytes_mut()[range.start..][..read.len()].copy_from_slice(read);
                Ok(Slot::int(n as i32))
            }
        }
    }

    /// writeSingle
    pub(crate) fn io_write_single(&mut self, stream: ju4, byte: i32) -> Result<Slot> { self.io_write(stream, &[byte as u8]) }

    /// writeBytes
    pub(crate) fn io_write_bytes(&mut self, stream: ju4, bytes: ju4, off: i32, len: i32) -> Result<Slot> {
        let range = self.io_range(bytes, off, len)?;
        // A copy: the array can move while the thread is in native code.
        let copy = vm!(self, heap).get_array_view(bytes)?.bytes()[range].to_vec();
        self.io_write(stream, &copy)
    }

    fn io_write(&mut self, stream: ju4, mut bytes: &[u8]) -> Result<Slot> {
        let stream = self.gc_root(stream);
        while !bytes.is_empty() {
            // Each time: another thread can close it.
            let fd = self.io_fd(stream.get())?;
            match self.blocking_native(true, || unsafe { restartable(|| libc::write(fd, bytes.as_ptr().cast(), bytes.len())) }) {
                -1 => return Err(self.io_exception(errno(), "Write error")),
                n => bytes = &bytes[n as usize..],
            }
        }
        Ok(Slot::NONE)
    }
}

/// RESTARTABLE of io_util_md.h
pub(crate) fn restartable(mut call: impl FnMut() -> isize) -> isize {
    loop {
        let result = call();
        if result != -1 || errno() != libc::EINTR { return result; }
    }
}
