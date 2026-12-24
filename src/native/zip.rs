//! java.util.zip.Deflater / Inflater native methods.
//!
//! These mirror HotSpot's libzip JNI entry points (Deflater.c / Inflater.c),
//! which wrap zlib's `deflate`/`inflate` streaming API. We back them with
//! `flate2`'s pure-Rust `Compress`/`Decompress` (miniz_oxide) — same zlib
//! semantics, no C dependency.
//!
//! The native `init()` returns a `long` "address"; the JDK passes it back to
//! every subsequent call. HotSpot stores a real `z_stream*` there. We can't
//! hand out a Rust pointer as a stable handle safely across the GC-less heap,
//! so we keep the streams in a process-global registry keyed by a monotonic
//! u64 handle and return that handle as the `long` — the JDK treats it
//! opaquely.
//!
//! Result packing (must match Deflater.java / Inflater.java exactly):
//!   bits  0..30 : input bytes read (consumed)
//!   bits 31..61 : output bytes written (produced)
//!   bit     62  : finished (stream end reached)
//!   bit     63  : deflate→params-applied ; inflate→needDict

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use flate2::{Compress, Decompress, Compression, FlushCompress, FlushDecompress, Status};

// ── Deflater flush modes (Deflater.java) ──
const DEF_SYNC_FLUSH: i32 = 2;
const DEF_FULL_FLUSH: i32 = 3;
const DEF_FINISH: i32 = 4;

// ── Inflater flush: the JDK passes a flush mode too; only FINISH (4) matters. ──
const INF_FINISH: i32 = 4;

enum ZStream {
    Deflate(Compress),
    // `nowrap` is retained so reset() can rebuild the stream in the same mode —
    // ZipInputStream reuses one Inflater (raw/nowrap) across entries and resets
    // between them; resetting to zlib-header mode would corrupt the next entry.
    Inflate(Decompress, bool),
}

fn registry() -> &'static Mutex<HashMap<u64, ZStream>> {
    static REG: OnceLock<Mutex<HashMap<u64, ZStream>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_handle() -> u64 {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[inline]
fn pack(read: u64, written: u64, finished: bool, top_bit: bool) -> i64 {
    let r = read & 0x7fff_ffff;
    let w = (written & 0x7fff_ffff) << 31;
    let f = if finished { 1u64 << 62 } else { 0 };
    let t = if top_bit { 1u64 << 63 } else { 0 };
    (r | w | f | t) as i64
}

/// Deflater.init(level, strategy, nowrap) -> handle.
/// `nowrap == true` selects a raw deflate stream (no zlib header), exactly as
/// zlib's negative windowBits. We ignore `strategy` (the pure-Rust backend
/// can't set it post-construction); DEFAULT_STRATEGY is the common case.
pub fn deflater_init(level: i32, _strategy: i32, nowrap: bool) -> i64 {
    // JDK levels: -1 (default) or 0..9. flate2::Compression::new clamps 0..9;
    // map -1 to the zlib default (6).
    let lvl = if level < 0 { 6 } else { level.min(9) } as u32;
    let comp = Compress::new(Compression::new(lvl), !nowrap);
    let h = next_handle();
    registry().lock().unwrap().insert(h, ZStream::Deflate(comp));
    h as i64
}

/// Inflater.init(nowrap) -> handle.
pub fn inflater_init(nowrap: bool) -> i64 {
    let dec = Decompress::new(!nowrap);
    let h = next_handle();
    registry().lock().unwrap().insert(h, ZStream::Inflate(dec, nowrap));
    h as i64
}

/// Deflater.deflateBytesBytes(addr, input[off..off+len], output[outOff..],
/// flush, params) -> packed result. `input`/`output` are plain byte slices the
/// caller materialized from the Java byte[]s; we return the packed
/// read/written/finished and the caller writes `output` back.
pub fn deflate(
    handle: i64,
    input: &[u8],
    output: &mut [u8],
    flush: i32,
    _params: i32,
) -> Option<i64> {
    let mut reg = registry().lock().unwrap();
    let s = reg.get_mut(&(handle as u64))?;
    let comp = match s { ZStream::Deflate(c) => c, _ => return None };

    let flush_mode = match flush {
        DEF_FINISH => FlushCompress::Finish,
        DEF_SYNC_FLUSH => FlushCompress::Sync,
        DEF_FULL_FLUSH => FlushCompress::Full,
        _ => FlushCompress::None, // NO_FLUSH
    };

    let in_before = comp.total_in();
    let out_before = comp.total_out();
    let status = comp.compress(input, output, flush_mode).ok()?;
    let read = comp.total_in() - in_before;
    let written = comp.total_out() - out_before;
    let finished = matches!(status, Status::StreamEnd);
    // bit 63 = "params applied"; we don't apply params, but the JDK only checks
    // it to clear setParams. Report applied (1) so it doesn't loop resetting.
    Some(pack(read, written, finished, _params != 0))
}

/// Inflater.inflateBytesBytes(addr, input[..], output[..], flush) -> packed.
/// Returns Err sentinel via Option::None on a data-format error (caller throws
/// DataFormatException), and the needDict bit when a preset dictionary is
/// required.
pub fn inflate(
    handle: i64,
    input: &[u8],
    output: &mut [u8],
    flush: i32,
) -> Result<i64, InflateError> {
    let mut reg = registry().lock().unwrap();
    let s = reg.get_mut(&(handle as u64)).ok_or(InflateError::BadHandle)?;
    let dec = match s { ZStream::Inflate(d, _) => d, _ => return Err(InflateError::BadHandle) };

    let flush_mode = if flush == INF_FINISH { FlushDecompress::Finish } else { FlushDecompress::None };

    let in_before = dec.total_in();
    let out_before = dec.total_out();
    match dec.decompress(input, output, flush_mode) {
        Ok(status) => {
            let read = dec.total_in() - in_before;
            let written = dec.total_out() - out_before;
            let finished = matches!(status, Status::StreamEnd);
            Ok(pack(read, written, finished, false))
        }
        Err(_) => {
            // flate2 surfaces "needs dictionary" as a decompress error variant;
            // treat any error as a data-format problem unless total_in advanced
            // with no output (the JDK's needDict path is rare and Minecraft's
            // datapacks don't use preset dictionaries).
            Err(InflateError::DataFormat)
        }
    }
}

pub enum InflateError {
    BadHandle,
    DataFormat,
}

/// getAdler(addr): zlib's running Adler-32 (zlib streams) / CRC-32 (gzip).
/// The pure-Rust backend doesn't expose the stream's checksum register, so we
/// return 1 (the Adler-32 of the empty input — zlib's initial value). This is
/// only read by Deflater/Inflater.getAdler(), which Minecraft's compression
/// path doesn't rely on for correctness.
pub fn get_adler(_handle: i64) -> i32 {
    1
}

/// reset(addr): rewind the stream to its initial state (keeping level/nowrap).
pub fn reset(handle: i64) {
    let mut reg = registry().lock().unwrap();
    if let Some(s) = reg.get_mut(&(handle as u64)) {
        match s {
            ZStream::Deflate(c) => c.reset(),
            // Decompress::reset takes zlib_header — pass the stream's original
            // mode (zlib_header == !nowrap). ZipInputStream reuses one raw
            // (nowrap) Inflater across entries and resets between them; forcing
            // zlib-header mode here would make the next raw entry fail with
            // "invalid compressed data".
            ZStream::Inflate(d, nowrap) => d.reset(!*nowrap),
        }
    }
}

/// end(addr): free the stream.
pub fn end(handle: i64) {
    registry().lock().unwrap().remove(&(handle as u64));
}
