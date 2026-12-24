//! java.util.zip: libzip's Inflater.c, Deflater.c, CRC32.c and Adler32.c. As there, the streams are
//! those of the system's zlib, and Java has their address.

use std::ffi::{c_char, c_int, CStr};

use color_eyre::eyre::Result;
use libz_sys as z;

use crate::native::native_args::NativeArgs;
use crate::runtime::jvm::{vm, JavaThread};
use crate::runtime::types::Slot;

type Native = fn(&mut JavaThread, &NativeArgs, &str, &str, &str) -> Result<Slot>;
type Stream = *mut z::z_stream;

const INFLATER: &str = "java/util/zip/Inflater";
const DEFLATER: &str = "java/util/zip/Deflater";
const CRC32: &str = "java/util/zip/CRC32";
const ADLER32: &str = "java/util/zip/Adler32";

const DATA_FORMAT: &str = "java/util/zip/DataFormatException";
const ILLEGAL_ARGUMENT: &str = "java/lang/IllegalArgumentException";
const INTERNAL_ERROR: &str = "java/lang/InternalError";
const OUT_OF_MEMORY: &str = "java/lang/OutOfMemoryError";

/// zutil.h
const DEF_MEM_LEVEL: c_int = 8;
const MAX_WBITS: c_int = 15;

/// A checksum, of zlib.
type Checksum = unsafe extern "C" fn(z::uLong, *const u8, z::uInt) -> z::uLong;

/// Bytes of an array, which stay where they are until the thread may collect, or of a buffer.
#[derive(Clone, Copy)]
struct Bytes {
    start: *mut u8,
    len: u32,
    in_heap: bool,
}

impl JavaThread {
    pub(crate) fn lookup_zip(class: &str, name: &str) -> Option<Native> {
        Some(match (class, name) {
            (INFLATER, "initIDs") => |_, _, _, _, _| Ok(Slot::NONE),
            (INFLATER, "init") => |jt, args, _, _, _| jt.inflate_init(args.params[0].as_int() != 0),
            (INFLATER, "setDictionary" | "setDictionaryBuffer") => |jt, args, _, name, _| {
                let (stream, bytes, _) = jt.stream_and_bytes(args, name == "setDictionary")?;
                // SAFETY: of a stream that Java hasn't ended, and bytes that it has checked.
                match unsafe { z::inflateSetDictionary(stream, bytes.start, bytes.len) } {
                    z::Z_OK => Ok(Slot::NONE),
                    z::Z_STREAM_ERROR | z::Z_DATA_ERROR => jt.throw_zip(ILLEGAL_ARGUMENT, message(stream)),
                    _ => jt.throw_zip(INTERNAL_ERROR, message(stream)),
                }
            },
            (INFLATER, "inflateBytesBytes") => |jt, args, _, _, _| jt.inflate_bytes(args, true, true),
            (INFLATER, "inflateBytesBuffer") => |jt, args, _, _, _| jt.inflate_bytes(args, true, false),
            (INFLATER, "inflateBufferBytes") => |jt, args, _, _, _| jt.inflate_bytes(args, false, true),
            (INFLATER, "inflateBufferBuffer") => |jt, args, _, _, _| jt.inflate_bytes(args, false, false),
            (INFLATER, "reset") => |jt, args, _, _, _| {
                // SAFETY: of a stream that Java hasn't ended.
                if unsafe { z::inflateReset(stream(args)) } == z::Z_OK { Ok(Slot::NONE) } else { jt.throw_zip(INTERNAL_ERROR, None) }
            },
            (INFLATER, "end") => |jt, args, _, _, _| {
                // SAFETY: Java ends a stream once.
                if unsafe { z::inflateEnd(stream(args)) } == z::Z_STREAM_ERROR { return jt.throw_zip(INTERNAL_ERROR, None); }
                unsafe { libc::free(stream(args).cast()) };
                Ok(Slot::NONE)
            },

            (DEFLATER, "init") => |jt, args, _, _, _| jt.deflate_init(args.params[0].as_int(), args.params[1].as_int(), args.params[2].as_int() != 0),
            (DEFLATER, "setDictionary" | "setDictionaryBuffer") => |jt, args, _, name, _| {
                let (stream, bytes, _) = jt.stream_and_bytes(args, name == "setDictionary")?;
                // SAFETY: as for the Inflater.
                match unsafe { z::deflateSetDictionary(stream, bytes.start, bytes.len) } {
                    z::Z_OK => Ok(Slot::NONE),
                    z::Z_STREAM_ERROR => jt.throw_zip(ILLEGAL_ARGUMENT, None),
                    _ => jt.throw_zip(INTERNAL_ERROR, message(stream).or(Some("unknown error in checkSetDictionaryResult".into()))),
                }
            },
            (DEFLATER, "deflateBytesBytes") => |jt, args, _, _, _| jt.deflate_bytes(args, true, true),
            (DEFLATER, "deflateBytesBuffer") => |jt, args, _, _, _| jt.deflate_bytes(args, true, false),
            (DEFLATER, "deflateBufferBytes") => |jt, args, _, _, _| jt.deflate_bytes(args, false, true),
            (DEFLATER, "deflateBufferBuffer") => |jt, args, _, _, _| jt.deflate_bytes(args, false, false),
            (DEFLATER, "reset") => |jt, args, _, _, _| {
                // SAFETY: of a stream that Java hasn't ended.
                if unsafe { z::deflateReset(stream(args)) } == z::Z_OK { Ok(Slot::NONE) } else { jt.throw_zip(INTERNAL_ERROR, Some("deflateReset failed".into())) }
            },
            (DEFLATER, "end") => |jt, args, _, _, _| {
                // SAFETY: Java ends a stream once.
                if unsafe { z::deflateEnd(stream(args)) } == z::Z_STREAM_ERROR { return jt.throw_zip(INTERNAL_ERROR, Some("deflateEnd failed".into())); }
                unsafe { libc::free(stream(args).cast()) };
                Ok(Slot::NONE)
            },

            // SAFETY: of a stream that Java hasn't ended.
            (INFLATER | DEFLATER, "getAdler") => |_, args, _, _, _| Ok(Slot::int(unsafe { (*stream(args)).adler } as i32)),

            (CRC32, "update") => |_, args, _, _, _| Ok(checksum_of_byte(z::crc32, args)),
            (CRC32, "updateBytes0") => |jt, args, _, _, _| jt.checksum_of_array(z::crc32, args),
            (CRC32, "updateByteBuffer0") => |jt, args, _, _, _| Ok(jt.checksum_of_buffer(z::crc32, args)),
            (ADLER32, "update") => |_, args, _, _, _| Ok(checksum_of_byte(z::adler32, args)),
            (ADLER32, "updateBytes") => |jt, args, _, _, _| jt.checksum_of_array(z::adler32, args),
            (ADLER32, "updateByteBuffer") => |jt, args, _, _, _| Ok(jt.checksum_of_buffer(z::adler32, args)),
            _ => return None,
        })
    }

    fn inflate_init(&mut self, nowrap: bool) -> Result<Slot> {
        let Some(stream) = new_stream() else { return self.throw_zip(OUT_OF_MEMORY, None) };
        let bits = if nowrap { -MAX_WBITS } else { MAX_WBITS };
        // SAFETY: zeros are a new stream.
        let result = unsafe { z::inflateInit2_(stream, bits, z::zlibVersion(), size_of::<z::z_stream>() as c_int) };
        self.stream_or_error(stream, result)
    }

    fn deflate_init(&mut self, level: i32, strategy: i32, nowrap: bool) -> Result<Slot> {
        let Some(stream) = new_stream() else { return self.throw_zip(OUT_OF_MEMORY, None) };
        let bits = if nowrap { -MAX_WBITS } else { MAX_WBITS };
        // SAFETY: zeros are a new stream.
        let result = unsafe {
            z::deflateInit2_(stream, level, z::Z_DEFLATED, bits, DEF_MEM_LEVEL, strategy, z::zlibVersion(), size_of::<z::z_stream>() as c_int)
        };
        if result == z::Z_STREAM_ERROR {
            // SAFETY: Java doesn't get it.
            unsafe { libc::free(stream.cast()) };
            return self.throw_zip(ILLEGAL_ARGUMENT, None);
        }
        self.stream_or_error(stream, result)
    }

    fn stream_or_error(&mut self, stream: Stream, result: c_int) -> Result<Slot> {
        if result == z::Z_OK { return Ok(Slot::long(stream as i64)); }
        let text = message(stream).unwrap_or_else(|| match result {
            z::Z_VERSION_ERROR => "zlib returned Z_VERSION_ERROR: compile time and runtime zlib implementations differ",
            z::Z_STREAM_ERROR => "inflateInit2 returned Z_STREAM_ERROR",
            _ => "unknown error initializing zlib library",
        }.into());
        // SAFETY: Java doesn't get it.
        unsafe { libc::free(stream.cast()) };
        if result == z::Z_MEM_ERROR { self.throw_zip(OUT_OF_MEMORY, None) } else { self.throw_zip(INTERNAL_ERROR, Some(text)) }
    }

    /// doInflate and checkInflateStatus
    fn inflate_bytes(&mut self, args: &NativeArgs, from_array: bool, to_array: bool) -> Result<Slot> {
        let (stream, input, next) = self.stream_and_bytes(args, from_array)?;
        let (output, _) = self.bytes(args, next, to_array)?;
        let result = self.run_stream(stream, input, output, |stream| unsafe { z::inflate(stream, z::Z_PARTIAL_FLUSH) });
        let (read, written) = progress(stream, input, output);
        match result {
            z::Z_OK | z::Z_STREAM_END | z::Z_NEED_DICT => Ok(packed(read, written, result == z::Z_STREAM_END, result == z::Z_NEED_DICT)),
            z::Z_BUF_ERROR => Ok(packed(0, 0, false, false)),
            z::Z_DATA_ERROR => {
                let inflater = vm!(self, heap).get_obj_view(args.this()?)?;
                inflater.put_field("inputConsumed", Slot::int(read as i32))?;
                inflater.put_field("outputConsumed", Slot::int(written as i32))?;
                self.throw_zip(DATA_FORMAT, message(stream))
            }
            z::Z_MEM_ERROR => self.throw_zip(OUT_OF_MEMORY, None),
            _ => self.throw_zip(INTERNAL_ERROR, message(stream)),
        }
    }

    /// doDeflate and checkDeflateStatus
    fn deflate_bytes(&mut self, args: &NativeArgs, from_array: bool, to_array: bool) -> Result<Slot> {
        let (stream, input, next) = self.stream_and_bytes(args, from_array)?;
        let (output, next) = self.bytes(args, next, to_array)?;
        let (flush, params) = (args.params[next].as_int(), args.params[next + 1].as_int());
        let set_params = params & 1 != 0;
        let result = self.run_stream(stream, input, output, |stream| unsafe {
            if set_params { z::deflateParams(stream, params >> 3, (params >> 1) & 3) } else { z::deflate(stream, flush) }
        });
        let (read, written) = progress(stream, input, output);
        match result {
            z::Z_OK | z::Z_BUF_ERROR => Ok(packed(read, written, false, set_params && result != z::Z_OK)),
            z::Z_STREAM_END if !set_params => Ok(packed(read, written, true, false)),
            _ => {
                let unknown = if set_params { "unknown error in checkDeflateStatus, setParams case" } else { "unknown error in checkDeflateStatus" };
                self.throw_zip(INTERNAL_ERROR, message(stream).or(Some(unknown.into())))
            }
        }
    }

    /// Runs `f` on the stream with this input and output.
    fn run_stream(&mut self, stream: Stream, input: Bytes, output: Bytes, f: impl FnOnce(Stream) -> c_int) -> c_int {
        // SAFETY: Java holds the lock of the stream's owner, and has checked the bytes.
        unsafe {
            (*stream).next_in = input.start;
            (*stream).avail_in = input.len;
            (*stream).next_out = output.start;
            (*stream).avail_out = output.len;
        }
        // As between GetPrimitiveArrayCritical and its release, no collection moves an array.
        if input.in_heap || output.in_heap { f(stream) } else { self.blocking_native(false, || f(stream)) }
    }

    /// The first parameters: a stream and bytes. And the index of the next one.
    fn stream_and_bytes(&mut self, args: &NativeArgs, in_array: bool) -> Result<(Stream, Bytes, usize)> {
        let (bytes, next) = self.bytes(args, 1, in_array)?;
        Ok((stream(args), bytes, next))
    }

    /// The parameters from `first`: an array, offset and length, or an address and length. And the index of the next one.
    fn bytes(&mut self, args: &NativeArgs, first: usize, in_array: bool) -> Result<(Bytes, usize)> {
        let int = |i: usize| args.params[first + i].as_int() as usize;
        if !in_array {
            return Ok((Bytes { start: args.params[first].as_long() as *mut u8, len: int(1) as u32, in_heap: false }, first + 2));
        }
        let mut array = vm!(self, heap).get_array_view(args.params[first].as_ref())?;
        let bytes = &mut array.bytes_mut()[int(1)..][..int(2)];
        Ok((Bytes { start: bytes.as_mut_ptr(), len: bytes.len() as u32, in_heap: true }, first + 3))
    }

    fn checksum_of_array(&mut self, f: Checksum, args: &NativeArgs) -> Result<Slot> {
        let (bytes, _) = self.bytes(args, 1, true)?;
        // SAFETY: the bytes are in the array, which doesn't move here.
        Ok(Slot::int(unsafe { f(args.params[0].as_int() as u32 as z::uLong, bytes.start, bytes.len) } as i32))
    }

    fn checksum_of_buffer(&mut self, f: Checksum, args: &NativeArgs) -> Slot {
        let start = (args.params[1].as_long() + args.params[2].as_int() as i64) as usize;
        let (sum, len) = (args.params[0].as_int() as u32, args.params[3].as_int() as u32);
        // SAFETY: Java has checked the range.
        Slot::int(self.blocking_native(false, || unsafe { f(sum as z::uLong, start as *const u8, len) }) as i32)
    }

    fn throw_zip(&mut self, class: &str, message: Option<String>) -> Result<Slot> {
        Err(match message {
            Some(message) => self.alloc_exception_msg(class, &message),
            None => self.alloc_exception(class),
        }.into())
    }
}

fn stream(args: &NativeArgs) -> Stream { args.params[0].as_long() as Stream }

fn new_stream() -> Option<Stream> {
    // SAFETY: zlib's own functions allocate if the stream has none.
    let stream: Stream = unsafe { libc::calloc(1, size_of::<z::z_stream>()) }.cast();
    (!stream.is_null()).then_some(stream)
}

fn message(stream: Stream) -> Option<String> {
    // SAFETY: null or a string constant of zlib.
    unsafe {
        let text: *const c_char = (*stream).msg;
        (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
    }
}

/// How much was read and written.
fn progress(stream: Stream, input: Bytes, output: Bytes) -> (u32, u32) {
    // SAFETY: of a stream that Java hasn't ended.
    unsafe { (input.len - (*stream).avail_in, output.len - (*stream).avail_out) }
}

/// The result for Java: `last` is needDict of the Inflater, and setParams of the Deflater.
fn packed(read: u32, written: u32, finished: bool, last: bool) -> Slot {
    Slot::long(read as i64 | (written as i64) << 31 | (finished as i64) << 62 | (last as i64) << 63)
}

fn checksum_of_byte(f: Checksum, args: &NativeArgs) -> Slot {
    let byte = args.params[1].as_int() as u8;
    // SAFETY: one byte.
    Slot::int(unsafe { f(args.params[0].as_int() as u32 as z::uLong, &byte, 1) } as i32)
}
